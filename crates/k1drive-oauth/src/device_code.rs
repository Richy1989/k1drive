//! The sign-in with a device code (OAuth 2.0 device authorization grant, RFC 8628; Microsoft's
//! device code flow): the service gives a code the person enters on any device, at an address
//! of its own, and the token endpoint is polled until they have signed in there. Nothing
//! listens on this computer, so it works over SSH and with no browser here.
//!
//! [`next_poll`] decides what follows each poll's answer; [`OAuthClient::wait_for_device_code`]
//! polls by it until the code expires.

use std::time::Duration;

use serde::Deserialize;

use crate::oauth_client::{OAuthClient, OAuthError, TokenResponse};

/// The grant type of a poll (RFC 8628 §3.4).
const DEVICE_CODE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// How much longer each `slow_down` makes the wait between polls (RFC 8628 §3.5).
const SLOW_DOWN_STEP: Duration = Duration::from_secs(5);

/// The longest wait between polls that a poll with no answer makes.
const LONGEST_INTERVAL: Duration = Duration::from_secs(60);

/// The service's answer to the request for a device code (RFC 8628 §3.2). The device code
/// itself is what the polls carry: it is never shown, and not printed by `Debug`.
#[derive(Clone, Deserialize)]
pub struct DeviceAuthorization {
    device_code: String,
    /// The code the person enters.
    pub user_code: String,
    /// Where they enter it.
    pub verification_uri: String,
    /// How many seconds the code works for.
    pub expires_in: u64,
    /// How many seconds to wait between polls; 5 when the service says none.
    #[serde(default = "five_seconds")]
    pub interval: u64,
}

fn five_seconds() -> u64 {
    5
}

impl std::fmt::Debug for DeviceAuthorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceAuthorization")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish_non_exhaustive()
    }
}

/// What the service answered one poll of the token endpoint (RFC 8628 §3.5).
#[derive(Debug)]
pub enum PollAnswer {
    /// The person signed in: the tokens.
    Tokens(TokenResponse),
    /// `authorization_pending`: nobody has finished signing in with the code yet.
    Pending,
    /// `slow_down`: polled too often.
    SlowDown,
    /// `authorization_declined`: the person declined the sign-in.
    Declined,
    /// `expired_token`: the code expired.
    Expired,
    /// `bad_verification_code`: the service does not know the device code polled with.
    BadCode { description: String },
    /// Any other error the service answered with, such as `invalid_client`.
    Refused { error: String, description: String },
    /// No answer came: why.
    Unreachable(String),
    /// A server error, or an answer that cannot be read: why.
    Transient(String),
}

impl PollAnswer {
    /// The answer a token request gave, by case.
    fn of(answer: Result<TokenResponse, OAuthError>) -> Self {
        match answer {
            Ok(tokens) => PollAnswer::Tokens(tokens),
            Err(OAuthError::Rejected { error, description }) => match error.as_str() {
                "authorization_pending" => PollAnswer::Pending,
                "slow_down" => PollAnswer::SlowDown,
                "authorization_declined" => PollAnswer::Declined,
                "expired_token" => PollAnswer::Expired,
                "bad_verification_code" => PollAnswer::BadCode { description },
                _ => PollAnswer::Refused { error, description },
            },
            Err(OAuthError::InvalidGrant(description)) => PollAnswer::Refused { error: "invalid_grant".into(), description },
            Err(OAuthError::Unreachable(why)) => PollAnswer::Unreachable(why),
            Err(OAuthError::Transient(why)) => PollAnswer::Transient(why),
        }
    }
}

/// Why a sign-in with a device code gave no tokens.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceCodeError {
    /// The person declined the sign-in.
    #[error("the sign-in was declined")]
    Declined,
    /// The code expired before anybody signed in with it.
    #[error("the code expired")]
    Expired,
    /// The service refused the polls.
    #[error("{error}: {description}")]
    Refused { error: String, description: String },
}

/// What follows a poll's answer ([`next_poll`]).
#[derive(Debug)]
pub enum NextPoll {
    /// Poll again once `interval` has passed; the polls after it wait as long.
    Again { interval: Duration },
    /// Signed in.
    Tokens(TokenResponse),
    /// The sign-in is over, with no tokens.
    Ended(DeviceCodeError),
}

/// What follows `answer`, the answer of a poll made `interval` after the one before: the
/// tokens, the end of the sign-in, or another poll and how long to wait for it. The service's
/// wish to be polled less often adds 5 seconds for good (RFC 8628 §3.5); a poll that got no
/// answer, or a server error, doubles the wait, up to a minute. The code's expiry ends the
/// polls whatever they are answered: [`OAuthClient::wait_for_device_code`].
pub fn next_poll(answer: PollAnswer, interval: Duration) -> NextPoll {
    match answer {
        PollAnswer::Tokens(tokens) => NextPoll::Tokens(tokens),
        PollAnswer::Pending => NextPoll::Again { interval },
        PollAnswer::SlowDown => NextPoll::Again { interval: interval + SLOW_DOWN_STEP },
        PollAnswer::Unreachable(_) | PollAnswer::Transient(_) => {
            NextPoll::Again { interval: (interval * 2).min(LONGEST_INTERVAL).max(interval) }
        }
        PollAnswer::Declined => NextPoll::Ended(DeviceCodeError::Declined),
        PollAnswer::Expired => NextPoll::Ended(DeviceCodeError::Expired),
        PollAnswer::BadCode { description } => {
            NextPoll::Ended(DeviceCodeError::Refused { error: "bad_verification_code".into(), description })
        }
        PollAnswer::Refused { error, description } => NextPoll::Ended(DeviceCodeError::Refused { error, description }),
    }
}

impl OAuthClient {
    /// Asks the service for a device code for this client's registration and scope (its
    /// device authorization endpoint, RFC 8628 §3.1). Nobody is signed in by it. A
    /// registration that does not allow public client flows is refused here
    /// (`invalid_client`, Microsoft's AADSTS70002), and so is a service that offers no device
    /// code, with no request (`unsupported_grant_type`).
    pub async fn request_device_code(&self) -> Result<DeviceAuthorization, OAuthError> {
        let Some(address) = &self.endpoints().device_authorization else {
            return Err(OAuthError::Rejected {
                error: "unsupported_grant_type".to_owned(),
                description: format!("{} offers no sign-in with a device code for this", self.endpoints().issuer),
            });
        };
        self.post_form(address, "devicecode", &[("client_id", self.client_id()), ("scope", self.scope())]).await
    }

    /// One poll of the token endpoint for `authorization`'s code (RFC 8628 §3.4).
    pub async fn poll_device_code(&self, authorization: &DeviceAuthorization) -> PollAnswer {
        PollAnswer::of(
            self.post_form(
                &self.endpoints().token,
                "token",
                &[
                    ("client_id", self.client_id()),
                    ("grant_type", DEVICE_CODE_GRANT),
                    ("device_code", authorization.device_code.as_str()),
                ],
            )
            .await,
        )
    }

    /// Polls until the person has signed in with `authorization`'s code, as [`next_poll`]
    /// says, waiting `interval` before each poll. Ends as [`DeviceCodeError::Expired`] once
    /// the code has expired, whatever the polls were answered.
    pub async fn wait_for_device_code(&self, authorization: &DeviceAuthorization) -> Result<TokenResponse, DeviceCodeError> {
        let polls = async {
            let mut interval = Duration::from_secs(authorization.interval);
            loop {
                tokio::time::sleep(interval).await;
                let answer = self.poll_device_code(authorization).await;
                if let PollAnswer::Unreachable(why) | PollAnswer::Transient(why) = &answer {
                    tracing::debug!("a poll for the device code got no answer: {why}");
                }
                match next_poll(answer, interval) {
                    NextPoll::Again { interval: next } => interval = next,
                    NextPoll::Tokens(tokens) => return Ok(tokens),
                    NextPoll::Ended(why) => return Err(why),
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(authorization.expires_in), polls)
            .await
            .unwrap_or(Err(DeviceCodeError::Expired))
    }
}

#[cfg(test)]
mod tests;
