//! An open request is done once the page is open: qwen3.5:2b kept opening more tabs and wrote an
//! essay after the song was playing. One that keeps inventing URLs (5 refused in a row for
//! vnexpress) gets the best real link opened by the app, for any model.
use super::*;
use serde_json::json;

pub(crate) struct Open;

fn finished(turn: &Turn<'_>) -> Option<String> {
    crate::agent::opened_new_page(&turn.steps, &turn.site, &turn.open_before)
        .map(|(title, url)| opened_note(&title, &url))
        .or_else(|| crate::agent::blocked_open(&turn.steps).map(|(_, url)| crate::agent::blocked_answer(&url)))
}

impl Guard for Open {
    /// Finish before calling the model when the page asked for is already open (the URL the user
    /// gave, opened by the session), or when it turned out to be a bot check.
    fn before_round<'a>(&'a mut self, turn: &'a mut Turn<'_>, round: usize) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            if round == 0 && turn.intent.opens() && !turn.wants_info {
                if let Some(text) = finished(turn) {
                    return Flow::Finish { text, reset: false };
                }
            }
            Flow::Continue
        })
    }

    fn after_round<'a>(&'a mut self, turn: &'a mut Turn<'_>) -> GuardFuture<'a, Flow> {
        Box::pin(async move {
            if turn.force_answer || !turn.intent.opens() || turn.wants_info {
                return Flow::Continue;
            }
            if crate::agent::opened_new_page(&turn.steps, &turn.site, &turn.open_before).is_none() && turn.refused >= 2 {
                if let Some(url) = crate::agent::first_result_url(&turn.steps, &turn.site) {
                    let step = turn.app_runs(turn.cap, "browser_open", json!({"url": url})).await;
                    turn.steps.push(step);
                }
            }
            match finished(turn) {
                Some(text) => Flow::Finish { text, reset: true },
                None => Flow::Continue,
            }
        })
    }
}
