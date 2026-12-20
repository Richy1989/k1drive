#!/usr/bin/env python3
"""The tests of wallet_relay.py by itself."""

import os
import socket
import subprocess
import sys
import tempfile

from wallet_relay import Relay, build_introduction

RELAY = os.path.join(os.path.dirname(os.path.abspath(__file__)), "wallet_relay.py")


def test_a_caller_is_introduced_after_an_authentication_that_came_in_pieces():
    wallet, wallet_end = socket.socketpair()
    bus, bus_end = socket.socketpair()
    relay = Relay(wallet, bus)
    relay.carry(wallet, b"\0AUTH EXTERNAL\r\nBEG")
    relay.carry(wallet, b"IN\r\n")
    assert bus_end.recv(1024) == b"\0AUTH EXTERNAL\r\nBEGIN\r\n"
    relay.carry(bus, build_introduction(":1.7").replace(b"GetAll", b"Delete"))
    assert wallet_end.recv(1024) == build_introduction(":1.7")


def test_the_relay_ends_with_the_failure_of_the_wallet():
    for wallet, status in (("exit 0", 0), ("exit 3", 3), ("kill -ABRT $$", 134)):
        with tempfile.TemporaryDirectory() as directory:
            command = [RELAY, "unix:path=/nonexistent", "sh", "-c", wallet]
            ended = subprocess.run(command, env={**os.environ, "XDG_RUNTIME_DIR": directory}, stderr=subprocess.DEVNULL)
            assert ended.returncode == status, (wallet, ended.returncode)


def test_a_stopped_relay_ends_after_its_wallet():
    # Neither wallet ends by itself when its connection closes; the first never connects.
    waits = "print(os.getpid(), flush=True); time.sleep(60)"
    connects = "bus = socket.socket(socket.AF_UNIX); bus.connect(os.environ['DBUS_SESSION_BUS_ADDRESS'][len('unix:path='):])"
    for wallet in (waits, f"{connects}; {waits}"):
        with tempfile.TemporaryDirectory() as directory, socket.socket(socket.AF_UNIX) as bus:
            bus.bind(os.path.join(directory, "bus"))
            bus.listen()
            command = [RELAY, f"unix:path={directory}/bus", sys.executable, "-c", f"import os, socket, time; {wallet}"]
            environment = {**os.environ, "XDG_RUNTIME_DIR": directory}
            with subprocess.Popen(command, env=environment, stdout=subprocess.PIPE, text=True) as relay:
                pid = int(relay.stdout.readline())
                relay.terminate()
                assert relay.wait() == 0, wallet
                assert not os.path.exists(f"/proc/{pid}"), wallet
                assert os.listdir(directory) == ["bus"], wallet


test_a_caller_is_introduced_after_an_authentication_that_came_in_pieces()
test_a_stopped_relay_ends_after_its_wallet()
test_the_relay_ends_with_the_failure_of_the_wallet()
