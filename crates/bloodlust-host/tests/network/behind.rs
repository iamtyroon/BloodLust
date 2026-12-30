//! What is behind a link: the files in a zip, and those that pages lead to.

use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{io, mem};

use bloodlust_host::Inside;
use bloodlust_link::protocol::{Header, Request};

use crate::rig::Rig;
use crate::server::{Out, Server, Then};

const SOON: Duration = Duration::from_secs(20);

fn request(url: String) -> Request {
    Request {
        url,
        ..Request::default()
    }
}

/// So many bytes of files, and the list of one of them at the end.
fn zip(before: usize) -> Vec<u8> {
    let name = b"the castle/of otranto.txt";
    let mut list = b"PK\x01\x02".to_vec();
    list.resize(46, 0);
    list[24..28].copy_from_slice(&1234_u32.to_le_bytes());
    list[28] = u8::try_from(name.len()).unwrap();
    list.extend(name);
    let mut all = vec![7; before];
    all.extend(&list);
    all.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    all.extend(u32::try_from(list.len()).unwrap().to_le_bytes());
    all.extend(u32::try_from(before).unwrap().to_le_bytes());
    all.extend([0, 0]);
    all
}

fn inside(url: String) -> Option<Vec<Inside>> {
    let rig = Rig::new();
    let (tell, told) = channel();
    let host = rig.host.as_ref().unwrap();
    host.look_inside(request(url), move |found| tell.send(found).unwrap());
    told.recv_timeout(SOON).unwrap()
}

#[test]
fn a_zip_is_looked_into_without_loading_it() {
    let all = zip(3_000_000);
    let server = Server::start(move |asked, out| {
        let length = all.len() as u64;
        if asked.path == "/whole.zip" {
            out.head("200 OK", &format!("Content-Length: {length}"))?;
            out.raw(&all)?;
            return Ok(Then::Close);
        }
        let (from, until) = asked.range().unwrap_or((0, None));
        let until = until.unwrap_or(length).min(length);
        let head = format!(
            "Content-Length: {}\nContent-Range: bytes {from}-{}/{length}",
            until - from,
            until - 1
        );
        out.head("206 Partial Content", &head)?;
        let range = usize::try_from(from).unwrap()..usize::try_from(until).unwrap();
        out.raw(&all[range])?;
        Ok(Then::Keep)
    });
    let wanted = Inside {
        name: "the castle/of otranto.txt".to_owned(),
        size: 1234,
    };
    assert_eq!(inside(server.url("/a.zip")), Some(vec![wanted]));
    let asked = server.asked();
    let least = asked.iter().filter_map(|own| own.range()?.1).count();
    assert_eq!(least, asked.len(), "never more than a part");
    // One that only gives all of it is left alone.
    assert_eq!(inside(server.url("/whole.zip")), None);
}

fn page(out: &mut Out<'_>, page: &str) -> io::Result<Then> {
    let head = format!("Content-Type: text/html\nContent-Length: {}", page.len());
    out.head("200 OK", &head)?;
    out.raw(page)?;
    Ok(Then::Keep)
}

fn files(request: Request, deep: bool) -> Option<Vec<String>> {
    let rig = Rig::new();
    let (tell, told) = channel();
    let host = rig.host.as_ref().unwrap();
    let is_file = |link: &str| link.contains(".zip");
    host.find_files(request, deep, is_file, move |found| {
        tell.send(found).unwrap();
    });
    told.recv_timeout(SOON).unwrap()
}

#[test]
fn the_files_of_a_page_are_found_and_those_of_the_pages_behind_it() {
    let server = Server::start(|asked, out| match &*asked.path {
        "/" => page(out, "<a href=one.zip> <a href=/more> <a href=gone>"),
        "/more" => page(out, "<a href=two.zip> <a href=one.zip> <a href=/far>"),
        "/far" => page(out, "<a href=three.zip>"),
        _ => {
            out.head("404 Not Found", "Content-Length: 0")?;
            Ok(Then::Keep)
        }
    });
    let find = |path, deep| files(request(server.url(path)), deep);
    let urls = |all: &[&str]| Some(all.iter().map(|own| server.url(own)).collect());
    assert_eq!(find("/", false), urls(&["/one.zip"]));
    assert_eq!(find("/", true), urls(&["/one.zip", "/two.zip"]));
    assert_eq!(find("/far", false), urls(&["/three.zip"]));
    assert_eq!(find("/gone", false), None);
}

#[test]
fn pages_are_only_read_at_the_site_that_the_first_one_leads_to() {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let notes = Arc::clone(&heard);
    let other = Server::start(move |asked, out| {
        let cookie = asked.header("Cookie").is_some();
        notes.lock().unwrap().push((asked.path.clone(), cookie));
        match &*asked.path {
            "/" => page(out, "<a href=/more>"),
            _ => page(out, "<a href=two.zip>"),
        }
    });
    // The same server under another name is another host.
    let away = format!("http://127.0.0.1:{}", other.port());
    let (near, far) = (other.url("/"), format!("{away}/"));
    let server = Server::start(move |asked, out| {
        let to = match &*asked.path {
            "/near" => &near,
            "/far" | "/away" => &far,
            _ => return page(out, "<a href=/away> <a href=one.zip>"),
        };
        let head = format!("Location: {to}\nContent-Length: 0");
        out.head("302 Found", &head)?;
        Ok(Then::Keep)
    });
    let find = |path| {
        let mut request = request(server.url(path));
        request.headers.push(Header {
            name: "Cookie".to_owned(),
            value: "a=1".to_owned(),
        });
        (files(request, true), mem::take(&mut *heard.lock().unwrap()))
    };
    let both = |cookie| vec![("/".to_owned(), cookie), ("/more".to_owned(), cookie)];
    // Another port of its own host still gets what was given for it.
    assert_eq!(
        find("/near"),
        (Some(vec![other.url("/two.zip")]), both(true))
    );
    let two = format!("{away}/two.zip");
    assert_eq!(find("/far"), (Some(vec![two]), both(false)));
    // A page behind it leads elsewhere, and nobody goes there.
    assert_eq!(find("/"), (Some(vec![server.url("/one.zip")]), Vec::new()));
}
