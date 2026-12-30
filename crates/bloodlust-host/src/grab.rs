//! Finds the files that a page leads to, and those of the pages behind it at the same site.

use std::collections::HashSet;

use bloodlust_link::protocol::{Request, TroubleKind};

use crate::http::{Address, Http, Part, is_harmless};
use crate::trouble::{Result, trouble};

/// Nobody's server is walked through as a whole.
const MOST_PAGES: usize = 60;
const MOST_FILES: usize = 2000;
const MOST_BYTES: usize = 4 * 1024 * 1024;

/// In these a tag is only text.
const WORDS: [&str; 4] = ["script", "style", "textarea", "title"];
/// The names of the marks that HTML itself needs.
const MARKS: [(&str, char); 5] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
];

/// The addresses of all files that `is_file` knows. `deep` also looks at the pages that this one
/// leads to.
pub(crate) async fn find(
    http: &Http,
    request: &Request,
    deep: bool,
    is_file: impl Fn(&str) -> bool,
) -> Result<Vec<String>> {
    let (home, text) = read(http, request, |_| true).await?;
    let (mut files, mut pages) = (Vec::new(), Vec::new());
    let mut seen = HashSet::from([plain(&Address::parse(&request.url)?), plain(&home)]);
    let mut sort = |from: &Address, text: &str, pages: Option<&mut Vec<Address>>| {
        let mut others = Vec::new();
        for link in links(from, text) {
            let address = plain(&link);
            if !seen.insert(address.clone()) {
                continue;
            }
            if !is_file(&address) {
                others.push(link);
            } else if files.len() < MOST_FILES {
                files.push(address);
            }
        }
        if let Some(pages) = pages {
            others.retain(|link| link.origin() == home.origin());
            others.truncate(MOST_PAGES);
            *pages = others;
        }
    };
    sort(&home, &text, deep.then_some(&mut pages));
    for page in pages {
        let own = request_for(&page, request)?;
        let within = |next: &Address| next.origin() == home.origin();
        // One that is gone keeps nobody from the others.
        if let Ok((from, text)) = read(http, &own, within).await {
            sort(&from, &text, None);
        }
    }
    Ok(files)
}

/// Asks for a page behind the first one. That one may have led to another host, which gets nothing
/// that was given for the first.
fn request_for(page: &Address, first: &Request) -> Result<Request> {
    let mut own = Request {
        url: page.as_str().to_owned(),
        ..first.clone()
    };
    if !page.is_home_of(&Address::parse(&first.url)?) {
        own.user.clear();
        own.password.clear();
        own.headers.retain(|header| is_harmless(&header.name));
    }
    Ok(own)
}

/// The text of a page and where it was found.
async fn read(
    http: &Http,
    request: &Request,
    allowed: impl Fn(&Address) -> bool,
) -> Result<(Address, String)> {
    let mut reply = http.ask_within(request, Part::All, allowed).await?;
    let is_page = reply.answer.media.to_ascii_lowercase().contains("html");
    if reply.answer.status != 200 || !is_page {
        return Err(trouble(TroubleKind::Unable, "this is no page"));
    }
    reply.can_be_read()?;
    let bytes = reply.body.read_all(MOST_BYTES, http.patience()).await?;
    let from = Address::parse(&reply.answer.url)?;
    Ok((from, String::from_utf8_lossy(&bytes).into_owned()))
}

/// Without what is only for the browser.
fn plain(address: &Address) -> String {
    let whole = address.as_str();
    whole.split('#').next().unwrap_or(whole).to_owned()
}

/// All that the tags of `text` lead to with `href` and `src`.
fn links(from: &Address, text: &str) -> Vec<Address> {
    let (mut base, mut all) = (None, Vec::new());
    let mut rest = text;
    while let Some((_, next)) = rest.split_once('<') {
        if next.starts_with("!--") {
            // It may end right where it begins.
            let words = next.get(1..).unwrap_or_default();
            rest = words.split_once("-->").map_or("", |(_, rest)| rest);
            continue;
        }
        rest = next;
        if !next.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let (tag, mut own) = next.split_at(next.find(ends_name).unwrap_or(next.len()));
        while let Some((name, value, after)) = attribute(own) {
            own = after;
            let is = |other: &str| name.eq_ignore_ascii_case(other);
            if tag.eq_ignore_ascii_case("base") {
                if base.is_none() && is("href") {
                    base = from.join(&decoded(value)).ok();
                }
            } else if is("href") || is("src") {
                all.push(decoded(value));
            }
        }
        rest = own;
        if WORDS.iter().any(|own| tag.eq_ignore_ascii_case(own)) {
            rest = behind(rest, tag);
        }
    }
    let base = base.as_ref().unwrap_or(from);
    all.iter().filter_map(|link| base.join(link).ok()).collect()
}

/// What comes after the text of such a tag.
fn behind<'a>(text: &'a str, tag: &str) -> &'a str {
    let end = format!("</{tag}");
    let mut places = text.as_bytes().windows(end.len());
    let at = places.position(|own| own.eq_ignore_ascii_case(end.as_bytes()));
    at.and_then(|at| text.get(at + end.len()..))
        .unwrap_or_default()
}

fn ends_name(c: char) -> bool {
    c.is_ascii_whitespace() || matches!(c, '/' | '>')
}

/// The next attribute of a tag with its value, and what follows. Nothing at the end of the tag.
fn attribute(text: &str) -> Option<(&str, &str, &str)> {
    let text = text.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
    let first = text.chars().next().filter(|first| *first != '>')?;
    let ends = |c: char| ends_name(c) || c == '=';
    let rest = text.get(first.len_utf8()..)?;
    let end = first.len_utf8() + rest.find(ends).unwrap_or(rest.len());
    let (name, rest) = text.split_at(end);
    let Some(value) = rest.trim_ascii_start().strip_prefix('=') else {
        return Some((name, "", rest));
    };
    let value = value.trim_ascii_start();
    if let Some(mark @ ('"' | '\'')) = value.chars().next() {
        let (value, rest) = value.get(1..)?.split_once(mark)?;
        return Some((name, value, rest));
    }
    let ends = |c: char| c.is_ascii_whitespace() || c == '>';
    let (value, rest) = value.split_at(value.find(ends).unwrap_or(value.len()));
    Some((name, value, rest))
}

/// An attribute as it is meant: `&amp;` and `&#38;` are both `&`. Of the names only those that stand
/// for the marks of HTML itself, as no other one has a place in an address.
fn decoded(value: &str) -> String {
    let mut all = String::with_capacity(value.len());
    let mut rest = value;
    while let Some((before, after)) = rest.split_once('&') {
        all.push_str(before);
        let found = after.split_once(';');
        let letter = found.and_then(|(name, after)| Some((letter_of(name)?, after)));
        let (letter, after) = letter.unwrap_or(('&', after));
        all.push(letter);
        rest = after;
    }
    all + rest
}

fn letter_of(name: &str) -> Option<char> {
    let Some(code) = name.strip_prefix('#') else {
        let known = MARKS.iter().find(|(own, _)| *own == name);
        return known.map(|(_, letter)| *letter);
    };
    let code = match code.strip_prefix(['x', 'X']) {
        Some(digits) => u32::from_str_radix(digits, 16),
        None => code.parse(),
    };
    char::from_u32(code.ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(page: &str) -> Vec<String> {
        let from = Address::parse("https://a.org/b/page.html").unwrap();
        links(&from, page).iter().map(plain).collect()
    }

    #[test]
    fn the_links_of_a_page_are_found_however_they_are_written() {
        let page = r#"1 < 2 <A HREF="c.zip">c</A><a class=x href='/d.zip?a=1&amp;b=2'><img src=e.png>
            <a data-href="no.zip" href = "https://b.org/f.iso#top"/> <a href="javascript:go()">
            <a title="a > b" download href=g.zip?x=1&#38;y=2&#x26;z=3&copy=4>"#;
        let wanted = [
            "https://a.org/b/c.zip",
            "https://a.org/d.zip?a=1&b=2",
            "https://a.org/b/e.png",
            "https://b.org/f.iso",
            "https://a.org/b/g.zip?x=1&y=2&z=3&copy=4",
        ];
        assert_eq!(found(page), wanted);
    }

    #[test]
    fn what_only_looks_like_a_link_is_none() {
        let page = r#"<!-- <a href="old.zip"> --><!--><a href="1.zip">
            <script>x = '<a href="no.zip">'</SCRIPT ><title><a href="no.zip"></title>
            <a href="2.zip"> href="no.zip" <a href="cut.zip"#;
        assert_eq!(
            found(page),
            ["https://a.org/b/1.zip", "https://a.org/b/2.zip"]
        );
    }

    #[test]
    fn links_are_read_from_the_base_that_the_page_names() {
        let page = r#"<base target=x><base href="/files/"><base href="/no/"><a href="a.zip">"#;
        assert_eq!(found(page), ["https://a.org/files/a.zip"]);
    }
}
