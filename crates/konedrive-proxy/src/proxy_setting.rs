//! The person's choice of proxy ([`ProxySetting`]), and the one proxy of their own it may
//! name ([`ProxyServer`]): its address ([`ProxyAddress`]) and the login it asks for
//! ([`ProxyLogin`]). What `Accounts.SetProxy` and `Accounts.SetManualProxy` take, what
//! `config.toml`'s `proxy`, `proxy_address` and `proxy_user_name` keep, and what
//! `Accounts.Proxy`, `Accounts.ProxyAddress` and `Accounts.ProxyUserName` say. A password is
//! the secret store's alone, and no text of this module ever holds one.
//!
//! **State owned:** none. A setting is made by [`ProxySetting::parse`] from the choice a
//! person made, or by [`ProxySetting::read`] from a choice and a proxy kept; a manual proxy by
//! [`ProxyServer::parse`] from what a person gave; either is refused with the reason when
//! KOneDrive cannot use it ([`SettingRefusal`]). The system's own entries are read in
//! [`crate::system_proxy`].
//!
//! **Tested without the rest:**
// test: system_none_and_manual_are_the_choices
// test: manual_takes_the_proxy_kept
// test: a_choice_and_a_kept_proxy_are_read_back
// test: a_choice_that_cannot_be_read_is_none
// test: a_manual_proxy_without_a_login_is_its_address
// test: a_user_name_and_a_password_are_its_login
// test: a_password_left_out_is_the_one_kept_for_the_same_proxy_and_user
// test: a_password_left_out_with_none_kept_is_refused
// test: a_password_without_a_user_name_is_refused
// test: a_login_is_never_shown
// test: an_address_of_each_scheme_is_kept_as_scheme_host_and_port
// test: an_address_is_written_back_as_it_is_kept
// test: what_is_not_an_address_is_refused_as_such
// test: a_scheme_other_than_the_three_is_refused
// test: an_address_without_a_port_is_refused
// test: an_address_with_a_login_is_refused_without_repeating_it
// test: an_address_with_a_path_is_refused
// test: socks5_hands_the_name_to_the_proxy

use std::fmt;

use url::Url;

/// The person's choice: one of three, for every account alike.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ProxySetting {
    /// What the system's settings say for each host (`crate::system_proxy`). A `config.toml`
    /// without the key means this.
    #[default]
    System,
    /// Every connection goes direct.
    NoProxy,
    /// Every connection goes through this proxy.
    Manual(ProxyServer),
}

impl ProxySetting {
    /// The choice a person made (`Accounts.SetProxy`): `system`, `none`, or `manual` for the
    /// proxy `kept`. Spaces around it are dropped.
    pub fn parse(asked: &str, kept: Option<&ProxyServer>) -> Result<Self, SettingRefusal> {
        match asked.trim() {
            "system" => Ok(Self::System),
            "none" => Ok(Self::NoProxy),
            "manual" => kept.cloned().map(Self::Manual).ok_or(SettingRefusal::NoAddressKept),
            _ => Err(SettingRefusal::NotAChoice),
        }
    }

    /// The setting a choice ([`choice`](Self::choice)) and the proxy kept make, as
    /// `config.toml` gives them; `None` for a choice of another word, or `manual` with no
    /// proxy kept.
    pub fn read(choice: &str, kept: Option<ProxyServer>) -> Option<Self> {
        match choice {
            "system" => Some(Self::System),
            "none" => Some(Self::NoProxy),
            "manual" => kept.map(Self::Manual),
            _ => None,
        }
    }

    /// The choice without its proxy, as `config.toml`'s `proxy` and `Accounts.Proxy` say
    /// it: `system`, `none` or `manual`.
    pub fn choice(&self) -> &'static str {
        match self {
            Self::System => "system",
            Self::NoProxy => "none",
            Self::Manual(_) => "manual",
        }
    }
}

/// Why a setting asked for was refused. Its text is the refusal's reason on the bus, as
/// `konedrivectl` and the window show it; it never repeats a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingRefusal {
    /// A choice other than `system`, `none` and `manual`.
    NotAChoice,
    /// `manual`, with no proxy kept to go through.
    NoAddressKept,
    /// An address that cannot be used.
    Address(AddressRefusal),
    /// A password given without a user name.
    PasswordWithoutUser,
    /// A user name without a password, and none kept for that proxy and user.
    NoPassword,
}

impl fmt::Display for SettingRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAChoice => f.write_str("the proxy setting is system, none or manual"),
            Self::NoAddressKept => f.write_str("no proxy address is kept; give one, such as http://proxy.example:3128"),
            Self::Address(refusal) => refusal.fmt(f),
            Self::PasswordWithoutUser => f.write_str("a password needs a user name"),
            Self::NoPassword => f.write_str("give the proxy's password"),
        }
    }
}

/// One proxy of a person's own, or one the system named: where it is, and the login it asks
/// for, if it asks for one. Written out, it is its address alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProxyServer {
    pub address: ProxyAddress,
    pub login: Option<ProxyLogin>,
}

impl ProxyServer {
    /// A manual proxy a person gave (`Accounts.SetManualProxy`): an address
    /// ([`ProxyAddress::parse`]), a user name, and its password. No user name is no login. A
    /// password left out is the one `kept` has for the same address and user name, if it
    /// has one. Spaces around the address and the user name are dropped; a password is taken
    /// as it is.
    pub fn parse(address: &str, user: &str, password: &str, kept: Option<&ProxyServer>) -> Result<Self, SettingRefusal> {
        let address = ProxyAddress::parse(address).map_err(SettingRefusal::Address)?;
        let user = user.trim();
        let login = match (user.is_empty(), password.is_empty()) {
            (true, true) => None,
            (true, false) => return Err(SettingRefusal::PasswordWithoutUser),
            (false, false) => Some(ProxyLogin::new(user, password)),
            (false, true) => {
                let same = kept
                    .filter(|kept| kept.address == address)
                    .and_then(|kept| kept.login.clone())
                    .filter(|login| login.user() == user && login.has_password());
                Some(same.ok_or(SettingRefusal::NoPassword)?)
            }
        };
        Ok(Self { address, login })
    }

    /// The user name it logs in with; empty for none.
    pub fn user(&self) -> &str {
        self.login.as_ref().map_or("", ProxyLogin::user)
    }
}

impl From<ProxyAddress> for ProxyServer {
    /// One that asks for no login.
    fn from(address: ProxyAddress) -> Self {
        Self { address, login: None }
    }
}

impl fmt::Display for ProxyServer {
    /// Its address: never its login.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.address.fmt(f)
    }
}

/// The login a proxy asks for: HTTP's Basic, or SOCKS5's user name and password. Its debug
/// form leaves the password out, and it has no other.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ProxyLogin {
    user: String,
    /// Empty while none is known: the secret store could not be read for it.
    password: String,
}

impl ProxyLogin {
    pub fn new(user: &str, password: &str) -> Self {
        Self { user: user.to_owned(), password: password.to_owned() }
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    /// What the proxy is given, and only that: never written to a log, the bus or a file
    /// but the secret store.
    pub fn password(&self) -> &str {
        &self.password
    }

    /// Whether the password is known: false while the secret store could not be read for it.
    pub fn has_password(&self) -> bool {
        !self.password.is_empty()
    }
}

impl fmt::Debug for ProxyLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProxyLogin").field("user", &self.user).finish_non_exhaustive()
    }
}

/// What kind of proxy an address names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProxyScheme {
    /// An HTTP proxy: a `CONNECT` tunnel for an `https://` URL, the request itself for an
    /// `http://` one.
    Http,
    /// The same, reached over TLS.
    Https,
    /// SOCKS version 5. It is given the host's name, and resolves it itself.
    Socks5,
}

impl ProxyScheme {
    fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks5 => "socks5",
        }
    }
}

/// Where one proxy is: its kind, its host and its port. Never a login: that is
/// [`ProxyLogin`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProxyAddress {
    scheme: ProxyScheme,
    /// As a URL writes it: a name, an IPv4 address, or an IPv6 address in brackets.
    host: String,
    port: u16,
}

impl ProxyAddress {
    /// An address a person gave: `http://`, `https://` or `socks5://`, a host and a port, and
    /// nothing after them. Spaces around it are dropped.
    pub fn parse(text: &str) -> Result<Self, AddressRefusal> {
        let text = text.trim();
        // A login is refused before anything else, so that no refusal repeats it: it is given
        // apart. A proxy's address has no `@` anywhere but in one.
        if text.contains('@') {
            return Err(AddressRefusal::Login);
        }
        let not_an_address = || AddressRefusal::NotAnAddress(text.to_owned());
        let Some((scheme, rest)) = text.split_once("://") else { return Err(not_an_address()) };
        let scheme_shaped = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
        if !scheme_shaped {
            return Err(not_an_address());
        }
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "http" => ProxyScheme::Http,
            "https" => ProxyScheme::Https,
            "socks5" => ProxyScheme::Socks5,
            other => return Err(AddressRefusal::Scheme(other.to_owned())),
        };
        // The host and the port are read as an `http://` URL's: `url` reads a `socks5://`
        // one's host as opaque text, without IDNA or lower case.
        let url = Url::parse(&format!("http://{rest}")).map_err(|_| not_an_address())?;
        let host = match url.host() {
            Some(host) if !host.to_string().is_empty() => host.to_string(),
            _ => return Err(not_an_address()),
        };
        // `url` leaves out a port that is `http`'s own (`:80`), so whether one was written
        // is read from the text.
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let port_written = authority.rsplit_once(':').is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
        let Some(port) = url.port_or_known_default().filter(|_| port_written) else {
            return Err(AddressRefusal::NoPort(text.to_owned()));
        };
        if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
            return Err(AddressRefusal::Path(text.to_owned()));
        }
        Ok(Self { scheme, host, port })
    }

    /// An address the system named, read in [`crate::system_proxy`].
    pub(crate) fn new(scheme: ProxyScheme, host: String, port: u16) -> Self {
        Self { scheme, host, port }
    }

    /// The URL `reqwest` is given for this proxy: for SOCKS5, the form that hands the host's
    /// name to the proxy (`socks5h`), as GLib's and the browsers' SOCKS5 do.
    pub(crate) fn proxy_url(&self) -> String {
        let scheme = match self.scheme {
            ProxyScheme::Socks5 => "socks5h",
            other => other.as_str(),
        };
        format!("{scheme}://{}:{}", self.host, self.port)
    }
}

impl fmt::Display for ProxyAddress {
    /// `scheme://host:port`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}:{}", self.scheme.as_str(), self.host, self.port)
    }
}

/// Why an address was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressRefusal {
    /// No `scheme://` and a host: the text as given.
    NotAnAddress(String),
    /// A scheme other than `http`, `https` and `socks5`.
    Scheme(String),
    /// No port after the host: the text as given.
    NoPort(String),
    /// A user name or a password, which are given apart. The text is not kept: it may hold a
    /// password.
    Login,
    /// Something after the host and the port: the text as given.
    Path(String),
}

impl fmt::Display for AddressRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnAddress(given) => write!(f, "{given:?} is not a proxy address, such as http://proxy.example:3128"),
            Self::Scheme(scheme) => write!(f, "{scheme}:// proxies are not supported: http://, https:// or socks5://"),
            Self::NoPort(given) => write!(f, "{given} has no port, such as :3128"),
            Self::Login => f.write_str("give the user name and the password apart from the address"),
            Self::Path(given) => write!(f, "{given} has more than a host and a port"),
        }
    }
}

#[cfg(test)]
mod tests;
