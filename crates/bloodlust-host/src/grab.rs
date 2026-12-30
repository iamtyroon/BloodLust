//! Finds the files that a page leads to, and those of the pages behind it at the same site.

use std::collections::HashSet;

use bloodlust_link::protocol::Request;

use crate::http::{Address, Http, Part};
use crate::trouble::Result;

/// Nobody's server is walked through as a whole.
const MOST_PAGES: usize = 60;
const MOST_FILES: usize = 2000;
const MOST_BYTES: usize = 4 * 1024 * 1024;

/// The addresses of all files that `is_file` knows. `deep` also looks at the pages that this one
/// leads to.
pub(crate) async fn find(
    http: &Http,
    request: &Request,
    deep: bool,
    is_file: impl Fn(&str) -> bool,
) -> Result<Vec<String>> {
    let first = Address::parse(&request.url)?;
    let (mut files, mut seen) = (Vec::new(), HashSet::new());
    let mut pages = vec![first.clone()];
    seen.insert(plain(&first));
    let mut at = 0;
    while let Some(page) = pages.get(at).cloned() {
        let own = Request {
            url: page.as_str().to_owned(),
            ..request.clone()
        };
        let read = read(http, &own).await;
        let links = match read {
            Ok(Some((from, text))) => links(&from, &text),
            Ok(None) => Vec::new(),
            // One that is gone keeps nobody from the others.
            Err(_) if at > 0 => Vec::new(),
            Err(trouble) => return Err(trouble),
        };
        for link in links {
            let address = plain(&link);
            if !seen.insert(address.clone()) {
                continue;
            }
            if is_file(&address) {
                if files.len() < MOST_FILES {
                    files.push(address);
                }
            } else if deep && at == 0 && link.origin() == first.origin() && pages.len() < MOST_PAGES
            {
                pages.push(link);
            }
        }
        at += 1;
    }
    Ok(files)
}

/// The text of a page and where it was found, or nothing when it is none.
async fn read(http: &Http, request: &Request) -> Result<Option<(Address, String)>> {
    let mut reply = http.ask(request, Part::All).await?;
    let is_page = reply.answer.media.to_ascii_lowercase().contains("html");
    if reply.answer.status != 200 || !is_page {
        return Ok(None);
    }
    reply.can_be_read()?;
    let bytes = reply.body.read_all(MOST_BYTES, http.patience()).await?;
    let from = Address::parse(&reply.answer.url)?;
    Ok(Some((from, String::from_utf8_lossy(&bytes).into_owned())))
}

/// Without what is only for the browser.
fn plain(address: &Address) -> String {
    let whole = address.as_str();
    whole.split('#').next().unwrap_or(whole).to_owned()
}

/// All that `text` leads to with `href` and `src`.
fn links(from: &Address, text: &str) -> Vec<Address> {
    let mut all = Vec::new();
    // It keeps the length, so that a place in one is the same in the other.
    let low = text.to_ascii_lowercase();
    for name in ["href", "src"] {
        for (at, _) in low.match_indices(name) {
            let begins = low
                .get(..at)
                .and_then(|before| before.chars().next_back())
                .is_some_and(char::is_whitespace);
            let value = text.get(at + name.len()..).filter(|_| begins);
            let link = value.and_then(value_of);
            all.extend(link.and_then(|link| from.join(&link.replace("&amp;", "&")).ok()));
        }
    }
    all
}

/// The value of an attribute, from its equals sign on.
fn value_of(text: &str) -> Option<&str> {
    let text = text.trim_start().strip_prefix('=')?.trim_start();
    match text.chars().next()? {
        mark @ ('"' | '\'') => text.get(1..)?.split(mark).next(),
        _ => text.split(|c: char| c.is_whitespace() || c == '>').next(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_links_of_a_page_are_found_however_they_are_written() {
        let from = Address::parse("https://a.org/b/page.html").unwrap();
        let text = r##"<A HREF="c.zip">c</A><a class=x href='/d.zip?a=1&amp;b=2'><img src=e.png>
            <a data-href="no.zip" href = "https://b.org/f.iso#top"> <a href="javascript:go()">"##;
        let found: Vec<String> = links(&from, text).iter().map(plain).collect();
        let wanted = [
            "https://a.org/b/c.zip",
            "https://a.org/d.zip?a=1&b=2",
            "https://b.org/f.iso",
            "https://a.org/b/e.png",
        ];
        assert_eq!(found, wanted);
    }
}
