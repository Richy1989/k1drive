#!/usr/bin/env python3
"""Runs GNOME Keyring on a session bus, and introduces each caller to it before its first call.

    wallet_relay.py <the bus's address> gnome-keyring-daemon <arguments>

The relay's socket is $XDG_RUNTIME_DIR/wallet-relay, until the wallet is connected. The relay ends
when the wallet does, with the wallet's failure if it failed; stopped by a SIGTERM, it stops the
wallet, and ends well once the wallet has ended.

GNOME Keyring registers a caller in an idle of its main loop, which is to run before the idle of
the caller's first call, and now and then runs after it. That call then finds no caller: a search
fails, a deletion is never answered, a read of a property aborts the wallet
(https://gitlab.gnome.org/GNOME/gnome-keyring/-/work_items/206; the fix is
https://gitlab.gnome.org/GNOME/gnome-keyring/-/merge_requests/119, in no release yet). busctl
makes each of its calls on a connection of its own, so each of them is a first call.

So the wallet's connection to the bus goes through here. Before the first call of a caller the
wallet gets one more in that caller's name, which needs no registration: GetAll on the Secret
Service. Its main loop answers it, so once the answer is here the registration is queued, and it
runs before any call queued later. The caller's own calls wait for that answer, which goes no
further. Nothing else is changed.
"""

import contextlib
import os
import select
import selectors
import signal
import socket
import struct
import subprocess
import sys

METHOD_CALL = 1
PATH, INTERFACE, MEMBER, REPLY_SERIAL, DESTINATION, SENDER, SIGNATURE = 1, 2, 3, 5, 6, 7, 8
# The serial of every introduction: callers count theirs from 1.
INTRODUCTION = 0xFFFFFFFF


def align(length, to):
    return (length + to - 1) // to * to


def take_messages(buffer):
    """Takes the whole D-Bus messages at the start of `buffer` out of it."""
    messages = []
    while len(buffer) >= 16:
        order = "<" if buffer[0] == ord("l") else ">"
        body, _, fields = struct.unpack_from(order + "III", buffer, 4)
        length = align(16 + fields, 8) + body
        if len(buffer) < length:
            break
        messages.append(bytes(buffer[:length]))
        del buffer[:length]
    return messages


def read_header_fields(message):
    """The header fields of a D-Bus message: their values by their codes."""
    order = "<" if message[0] == ord("l") else ">"
    end = 16 + struct.unpack_from(order + "I", message, 12)[0]
    fields, at = {}, 16
    while at < end:
        at = align(at, 8)
        code, kind = message[at], chr(message[at + 2])
        at += 4  # the code, and the value's signature of one type: its length, the type, a zero
        if kind == "g":
            length = message[at]
            at += 1
        else:
            at = align(at, 4)
            length = struct.unpack_from(order + "I", message, at)[0]
            at += 4
        if kind == "u":
            fields[code] = length
        else:
            fields[code] = message[at : at + length].decode()
            at += length + 1
    return fields


def build_introduction(caller):
    """The call that introduces `caller`, as the bus would deliver it."""
    fields = bytearray()
    for code, kind, value in (
        (PATH, b"o", b"/org/freedesktop/secrets"),
        (INTERFACE, b"s", b"org.freedesktop.DBus.Properties"),
        (MEMBER, b"s", b"GetAll"),
        (DESTINATION, b"s", b"org.freedesktop.secrets"),
        (SENDER, b"s", caller.encode()),
        (SIGNATURE, b"g", b"s"),
    ):
        fields += bytes(align(len(fields), 8) - len(fields)) + bytes((code, 1)) + kind + b"\0"
        fields += (bytes((len(value),)) if kind == b"g" else struct.pack("<I", len(value))) + value + b"\0"
    interface = b"org.freedesktop.Secret.Service"
    body = struct.pack("<I", len(interface)) + interface + b"\0"
    header = struct.pack("<cBBBIII", b"l", METHOD_CALL, 0, 1, len(body), INTRODUCTION, len(fields))
    return header + bytes(fields) + bytes(align(len(fields), 8) - len(fields)) + body


class Relay:
    """Carries what the wallet and the bus write to each other."""

    def __init__(self, wallet, bus):
        self.wallet = wallet
        self.bus = bus
        self.written = {wallet: bytearray(), bus: bytearray()}
        self.authenticated = False  # Until then the two exchange lines, not messages.
        self.known = set()  # The callers the wallet has answered an introduction of.
        self.waiting = {}  # The calls that wait for the introduction of their caller.

    def run(self):
        with selectors.DefaultSelector() as selector:
            selector.register(self.wallet, selectors.EVENT_READ)
            selector.register(self.bus, selectors.EVENT_READ)
            while True:
                for key, _ in selector.select():
                    data = key.fileobj.recv(65536)
                    if not data:
                        return
                    self.carry(key.fileobj, data)

    def carry(self, source, data):
        """Carries on what is whole of what `source` wrote, `data` the last of it."""
        written = self.written[source]
        written += data
        if not self.authenticated:
            lines = written.rfind(b"\n") + 1
            if source is self.wallet and b"BEGIN\r\n" in written:
                lines = written.index(b"BEGIN\r\n") + len(b"BEGIN\r\n")
                self.authenticated = True
            (self.bus if source is self.wallet else self.wallet).sendall(written[:lines])
            del written[:lines]
            if not self.authenticated:
                return
        for message in take_messages(written):
            (self.carry_to_bus if source is self.wallet else self.carry_to_wallet)(message)

    def carry_to_wallet(self, message):
        caller = read_header_fields(message).get(SENDER, "")
        if message[1] != METHOD_CALL or not caller.startswith(":") or caller in self.known:
            self.wallet.sendall(message)
        elif caller in self.waiting:
            self.waiting[caller].append(message)
        else:
            self.waiting[caller] = [message]
            self.wallet.sendall(build_introduction(caller))

    def carry_to_bus(self, message):
        fields = read_header_fields(message)
        if fields.get(REPLY_SERIAL) != INTRODUCTION:
            self.bus.sendall(message)
            return
        caller = fields[DESTINATION]
        self.known.add(caller)
        for call in self.waiting.pop(caller):
            self.wallet.sendall(call)


def stop(*_):
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    sys.exit(0)


def carry_until_the_end(wallet, listener, path, address):
    """Connects `wallet` to the bus at `address`, and carries until one of the two goes away."""
    try:
        # The wallet may end before it comes to the bus.
        ready, _, _ = select.select([listener, os.pidfd_open(wallet.pid)], [], [])
    finally:
        os.unlink(path)
    if listener in ready:
        connection, _ = listener.accept()
        with connection, socket.socket(socket.AF_UNIX) as bus:
            bus.connect(dict(part.split("=", 1) for part in address.removeprefix("unix:").split(","))["path"])
            with contextlib.suppress(ConnectionError):
                Relay(connection, bus).run()


def main():
    address, command = sys.argv[1], sys.argv[2:]
    path = os.path.join(os.environ["XDG_RUNTIME_DIR"], "wallet-relay")
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(path)
        listener.listen()
        # A stop waits until the wallet it has to stop is known.
        signal.signal(signal.SIGTERM, stop)
        signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTERM})
        wallet = subprocess.Popen(
            command,
            env={**os.environ, "DBUS_SESSION_BUS_ADDRESS": f"unix:path={path}"},
            preexec_fn=lambda: signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGTERM}),
        )
        try:
            signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGTERM})
            carry_until_the_end(wallet, listener, path, address)
            status = wallet.wait()
        finally:
            wallet.terminate()
            wallet.wait()
    print(f"GNOME Keyring ended with status {status}", file=sys.stderr)
    sys.exit(status if status >= 0 else 128 - status)  # A signal's, as a shell gives it.


if __name__ == "__main__":
    main()
