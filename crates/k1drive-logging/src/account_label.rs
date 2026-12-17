//! The account a line is of ([`account_span`]), named in the line by its label: a span the daemon
//! makes for each account, and that every line of the account's own work is in; and the layer
//! that keeps the span's label where the line finds it ([`AccountLabels`]). No message names
//! the account itself.
//!
//! A label changed while the daemon runs is recorded on the span again (`Span::record`), and the
//! lines from then on carry the new one.
//!
//! **Tested without the rest**, with the line (`line_format`'s tests):
// test: a_line_in_the_accounts_span_names_its_label
// test: a_label_recorded_again_is_the_one_named

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Span, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

/// The account span's target: the filter keeps it on whatever `RUST_LOG` says (`log_filter`).
pub const TARGET: &str = "k1drive_account";

/// The span of the account labelled `label`. At `error`, so that no filter of a level turns it
/// off.
pub fn account_span(label: &str) -> Span {
    tracing::error_span!(target: TARGET, "account", label)
}

/// The label of an account's span, as its line writes it.
#[derive(Debug, Clone)]
pub(crate) struct AccountLabel(pub(crate) String);

/// The layer that keeps the label of every account's span, as it is made and as it is recorded
/// again.
#[derive(Debug, Clone, Copy, Default)]
pub struct AccountLabels;

impl<S> Layer<S> for AccountLabels
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        if attributes.metadata().target() != TARGET {
            return;
        }
        let mut label = LabelField::default();
        attributes.record(&mut label);
        keep(label, id, &context);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, context: Context<'_, S>) {
        let mut label = LabelField::default();
        values.record(&mut label);
        keep(label, id, &context);
    }
}

/// The label given, if any, kept on the span `id`.
fn keep<S>(label: LabelField, id: &Id, context: &Context<'_, S>)
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let (Some(label), Some(span)) = (label.0, context.span(id)) else { return };
    if span.metadata().target() == TARGET {
        span.extensions_mut().replace(AccountLabel(label));
    }
}

/// The `label` field's value, among a span's fields.
#[derive(Default)]
struct LabelField(Option<String>);

impl Visit for LabelField {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "label" {
            self.0 = Some(value.to_owned());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "label" {
            self.0 = Some(format!("{value:?}"));
        }
    }
}
