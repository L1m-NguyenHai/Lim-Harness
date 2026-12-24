//! URLs the model opens or reads must come from the user's message or a tool result of this
//! turn, or be a page of the site open in the browser: small models invent plausible addresses
//! (5 refused in a row for vnexpress).
use super::*;

pub(crate) struct Grounding;

impl Guard for Grounding {
    fn before_tool<'a>(&'a mut self, turn: &'a mut Turn<'_>, tool: &'a str, args: &'a Value) -> GuardFuture<'a, Check> {
        Box::pin(async move {
            let url = args["url"].as_str().unwrap_or_default();
            if matches!(tool, "fetch_url" | "browser_open" | "tab_open") && !url.is_empty() && !crate::agent::exact_url_seen(url, &turn.seen)
                && !crate::agent::typed_by_user(url, &turn.question) {
                // A page of the site open in the browser is allowed, except opening it for an open
                // request: a guessed home page (youtube.com for a song) would end that turn as "Đã mở".
                let may_relate = tool == "fetch_url" || tool == "browser_open" && !turn.intent.opens();
                if may_relate && crate::agent::related_to_open_page(url, &turn.open_before, &turn.seen) {
                    return Check::Run;
                }
                return Check::Block(crate::agent::ungrounded(tool, args, &turn.seen)
                    .unwrap_or_else(|| "URL cần đến từ tin nhắn người dùng hoặc kết quả công cụ.".to_string()));
            }
            Check::Run
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(tool: &str, url: &str, open_page: bool) -> bool {
        check_message("có thông tin gì trong trang này", "", tool, url, open_page)
    }

    fn check_message(question: &str, result: &str, tool: &str, url: &str, open_page: bool) -> bool {
        let channel: Channel<Value> = Channel::new(|_| Ok(()));
        let (mut sequence, mut content) = (0u64, String::new());
        let intent = Intent { action: if open_page { "open_page" } else { "find_info" }.into(), ..Default::default() };
        let mut turn = Turn {
            channel: &channel, run: "r", session: "s", sequence: &mut sequence, content: &mut content,
            client: reqwest::Client::new(), cap: 2000, question: question.into(),
            web_search: true, thinks: false, messages: vec![], steps: vec![], seen: format!("{question}\n{result}"),
            intent, site: String::new(), user_url: None, open_before: vec!["https://fcbayern.com/en".into()],
            wants_info: false, force_answer: false, nudged: false, refused: 0, workspace: None,
        };
        let args = json!({"url": url});
        matches!(tauri::async_runtime::block_on(Grounding.before_tool(&mut turn, tool, &args)), Check::Run)
    }

    /// "có thông tin gì trong trang này" with fcbayern.com/en open: reading the site's home page is
    /// about the page the user means, not a made-up address.
    #[test]
    fn pages_of_the_open_site_are_grounded() {
        assert!(check("fetch_url", "https://fcbayern.com/", false));
        assert!(check("browser_open", "https://www.fcbayern.com", false));
        assert!(!check("fetch_url", "https://fcbayern.com/de/made-up-story", false), "invented path");
        assert!(!check("fetch_url", "https://realmadrid.com/", false), "another site");
        // An open request is not finished by a guessed home page of a site already open.
        assert!(!check("browser_open", "https://fcbayern.com/", true));
        assert!(check("fetch_url", "https://fcbayern.com/", true));
    }

    /// "mở trang vnexpress.net": the model's https://vnexpress.net is the page the user named.
    #[test]
    fn a_domain_typed_by_the_user_is_grounded() {
        let asked = "mở trang vnexpress.net";
        for tool in ["browser_open", "fetch_url"] {
            assert!(check_message(asked, "", tool, "https://vnexpress.net", true));
            assert!(check_message("xem github.com/a/b", "", tool, "https://github.com/a/b", true));
            assert!(!check_message(asked, "", tool, "https://vnexpress.net/tin-bia-dat-123.html", true), "invented path");
            assert!(!check_message(asked, "", tool, "https://tuoitre.vn", true), "another site");
            assert!(!check_message("mở báo", "Nguồn: vnexpress.net", tool, "https://vnexpress.net", true), "domain only in a tool result");
        }
    }
}
