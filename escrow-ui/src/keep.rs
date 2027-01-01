//! Choosing how long Escrow keeps a seal.

use std::rc::Rc;

use escrow_api::{MIN_KEEP_DAYS, ServerInfo};
use jiff::{SignedDuration, Timestamp};
use yew::prelude::*;
use yewi::prelude::*;

use crate::browser::{calendar_day, date, end_of_day};
use crate::components::field_error;

/// How long to offer, in days, apart from the longest that the server allows.
const USUAL: [u32; 4] = [30, 90, 180, 365];

/// The value of the choice that isn't a number of days.
const CHOOSE: &str = "date";

/// A seal that goes within this many days deserves a mention.
const SOON: i64 = 14;

#[derive(Debug, Clone, PartialEq)]
pub enum Keep {
    Days(u32),
    /// A day such as `2027-04-01`, as the browser writes it. It can be half typed.
    Until(AttrValue),
}

impl Keep {
    /// When that is, if the server would allow it.
    pub fn expires_at(&self, info: &ServerInfo) -> Option<Timestamp> {
        match self {
            Self::Days(days) => Some(from_now(*days)),
            Self::Until(day) => {
                let (first, last) = bounds(info);
                // Days written this way sort in order.
                (*day.as_str() >= *first && *day.as_str() <= *last)
                    .then(|| end_of_day(day))
                    .flatten()
            }
        }
    }
}

fn from_now(days: u32) -> Timestamp {
    Timestamp::now() + SignedDuration::from_hours(24 * i64::from(days))
}

/// The first and last days that can be chosen.
fn bounds(info: &ServerInfo) -> (String, String) {
    (
        calendar_day(from_now(MIN_KEEP_DAYS)),
        calendar_day(from_now(info.max_keep_days)),
    )
}

/// The numbers of days to offer, shortest first.
fn offered(info: &ServerInfo) -> Vec<u32> {
    let mut offered: Vec<_> = USUAL
        .into_iter()
        .filter(|days| *days < info.max_keep_days)
        .chain([info.default_keep_days(), info.max_keep_days])
        .collect();
    offered.sort_unstable();
    offered.dedup();
    offered
}

fn in_words(days: u32) -> String {
    match days {
        1 => "1 day".into(),
        365 => "1 year".into(),
        days if days % 365 == 0 => format!("{} years", days / 365),
        days => format!("{days} days"),
    }
}

/// How many days are left, if there are few enough to point out.
pub fn ends_soon(expires_at: Timestamp) -> Option<String> {
    let hours = expires_at.duration_since(Timestamp::now()).as_hours();
    match hours / 24 {
        days if days > SOON => None,
        days if days < 1 => Some("Less than a day left".into()),
        1 => Some("1 day left".into()),
        days => Some(format!("{days} days left")),
    }
}

#[derive(Properties, PartialEq)]
pub struct KeepInputProps {
    pub info: ServerInfo,
    pub keep: Keep,
    pub on_change: Callback<Keep>,
    #[prop_or_default]
    pub hint: AttrValue,
}

/// Offers a few lengths of time, and any day for those who have one in mind.
#[component]
pub fn KeepInput(props: &KeepInputProps) -> Html {
    let (first, last) = bounds(&props.info);
    let options: Rc<[(AttrValue, AttrValue)]> = offered(&props.info)
        .into_iter()
        .map(|days| {
            let label = format!("{}, until {}", in_words(days), date(from_now(days)));
            (days.to_string().into(), label.into())
        })
        .chain([(CHOOSE.into(), "Until a day you choose".into())])
        .collect();
    let value = match &props.keep {
        Keep::Days(days) => days.to_string(),
        Keep::Until(_) => CHOOSE.into(),
    };
    let on_choice = {
        let usual = calendar_day(from_now(props.info.default_keep_days()));
        props.on_change.reform(move |value: String| {
            value
                .parse()
                .map_or_else(|_| Keep::Until(usual.clone().into()), Keep::Days)
        })
    };
    let wrong = props.keep.expires_at(&props.info).is_none().then(|| {
        format!(
            "Choose a day from {} to {}.",
            date(from_now(MIN_KEEP_DAYS)),
            date(from_now(props.info.max_keep_days))
        )
    });
    html! {
        <Stack gap={Space::Sm}>
            <Field label="Keep it for" hint={props.hint.clone()}>
                <NativeSelect {options} {value} on_change={on_choice} />
            </Field>
            if let Keep::Until(day) = &props.keep {
                <Field label="Last day" error={field_error(wrong.as_deref().unwrap_or_default())}>
                    <TextInput kind={TextInputKind::Date} value={day.clone()} attrs={attrs! { "min" => first, "max" => last }}
                        on_input={props.on_change.reform(|day: String| Keep::Until(day.into()))} />
                </Field>
            }
        </Stack>
    }
}

#[cfg(test)]
mod tests {
    use escrow_api::SignUps;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(365, &[30, 90, 180, 365])]
    #[case(60, &[30, 60])]
    #[case(7, &[7])]
    #[case(730, &[30, 90, 180, 365, 730])]
    fn only_what_the_server_allows_is_offered(
        #[case] max_keep_days: u32,
        #[case] expected: &[u32],
    ) {
        let info = ServerInfo {
            setup_required: false,
            sign_ups: SignUps::Open,
            single_sign_on: None,
            max_content: 1,
            max_keep_days,
        };
        assert_eq!(offered(&info), expected);
        assert!(expected.contains(&info.default_keep_days()));
    }

    #[test]
    fn only_the_last_days_are_pointed_out() {
        let after =
            |hours: i64| ends_soon(Timestamp::now() + SignedDuration::from_mins(hours * 60 + 5));
        assert_eq!(after(24 * 20), None);
        assert_eq!(after(24 * 3).as_deref(), Some("3 days left"));
        assert_eq!(after(25).as_deref(), Some("1 day left"));
        assert_eq!(after(2).as_deref(), Some("Less than a day left"));
    }
}
