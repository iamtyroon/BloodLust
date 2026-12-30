//! Files over FTP, from a small server that does what it is told.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use bloodlust_link::protocol::{End, HostCall, HostReply, Request, VeinReport};

use crate::content;
use crate::rig::{Rig, Wish};

const SEED: u64 = 7;
const SIZE: u64 = 300_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Good,
    /// It knows neither parts nor sizes, and only the old way to open a connection.
    Old,
}

struct Server {
    port: u16,
    heard: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// Has `pub/a file.bin`, for everybody or for `me` with the password `word`.
    fn start(kind: Kind) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let all = Arc::clone(&heard);
        thread::spawn(move || {
            for wire in listener.incoming().map_while(Result::ok) {
                let heard = Arc::clone(&all);
                thread::spawn(move || talk(kind, wire, &heard));
            }
        });
        Self { port, heard }
    }

    fn url(&self, path: &str) -> String {
        format!("ftp://127.0.0.1:{}/{path}", self.port)
    }

    fn heard(&self, command: &str) -> bool {
        let heard = self.heard.lock().unwrap();
        heard.iter().any(|own| own == command)
    }
}

fn talk(kind: Kind, wire: TcpStream, heard: &Mutex<Vec<String>>) -> Option<()> {
    let mut out = wire.try_clone().ok()?;
    let mut say = move |words: &str| out.write_all(format!("{words}\r\n").as_bytes()).ok();
    say("220-Welcome\r\n 220 is no end\r\n220 Ready")?;
    let (mut user, mut data, mut from) = (String::new(), None, 0);
    for line in BufReader::new(wire).lines().map_while(Result::ok) {
        heard.lock().unwrap().push(line.clone());
        let (command, rest) = line.split_once(' ').unwrap_or((&line, ""));
        let is_there = rest == "pub/a file.bin";
        match command {
            "USER" => {
                rest.clone_into(&mut user);
                say("331 And the password?")?;
            }
            "PASS" if user == "me" && rest != "word" => say("530 No")?,
            "PASS" => say("230 Come in")?,
            "TYPE" => say("200 Good")?,
            "SIZE" | "MDTM" | "REST" | "EPSV" if kind == Kind::Old => say("502 What?")?,
            "SIZE" if is_there => say(&format!("213 {SIZE}"))?,
            "MDTM" if is_there => say("213 20240229120000")?,
            "EPSV" | "PASV" => {
                let own = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
                let port = own.local_addr().ok()?.port();
                data = Some(own);
                if command == "EPSV" {
                    say(&format!("229 Entering Extended Passive Mode (|||{port}|)"))?;
                } else {
                    // The address of its own network, which nobody outside can reach.
                    let [high, low] = port.to_be_bytes();
                    say(&format!("227 Passive (10,9,8,7,{high},{low})"))?;
                }
            }
            "REST" => {
                from = rest.parse().ok()?;
                say("350 From there")?;
            }
            "RETR" if is_there => {
                say("150 Here it comes")?;
                let (mut pipe, _) = data.take()?.accept().ok()?;
                // Whoever wants only a part hangs up.
                let _ = pipe.write_all(&content(SEED, from, SIZE));
                drop(pipe);
                say("226 Done")?;
            }
            _ => say("550 There is no such thing")?,
        }
    }
    Some(())
}

fn look(rig: &Rig, url: String) -> HostReply {
    rig.call(HostCall::Look {
        request: Request {
            url,
            ..Request::default()
        },
    })
}

#[test]
fn a_look_at_a_file_says_what_http_would_say() {
    let (server, rig) = (Server::start(Kind::Good), Rig::new());
    let HostReply::Answer(answer) = look(&rig, server.url("pub/a%20file.bin")) else {
        panic!("no answer");
    };
    assert_eq!((answer.size, answer.ranges), (Some(SIZE), true));
    assert_eq!(answer.modified, "Thu, 29 Feb 2024 12:00:00 GMT");
    assert!(server.heard("USER anonymous"));

    let refused = |url: String| match look(&rig, url) {
        HostReply::Failed(trouble) => trouble.answer.map(|answer| answer.status),
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(server.url("pub/nothing")), Some(404));
    let wrong = format!("ftp://me:guess@127.0.0.1:{}/pub/a%20file.bin", server.port);
    assert_eq!(refused(wrong), Some(401));
    // A line break in a path is no command.
    assert_eq!(refused(server.url("a%0D%0ADELE%20b")), None);
    assert!(!server.heard("DELE b"));
}

#[test]
fn a_file_comes_in_parts_or_in_one_go() {
    for kind in [Kind::Good, Kind::Old] {
        let (server, mut rig) = (Server::start(kind), Rig::new());
        let url = server.url("pub/a%20file.bin");
        rig.open(1, None);
        if kind == Kind::Good {
            for (lane, from, until) in [(1, 0, 100_000), (2, 100_000, SIZE)] {
                let wish = Wish {
                    from,
                    until: Some(until),
                    ..Wish::new(url.clone())
                };
                rig.draw(1, lane, wish);
            }
            // Either may be the first.
            for _ in 0..2 {
                let end = rig.wait(|report| match report {
                    VeinReport::Ended { end, .. } => Some(end.clone()),
                    _ => None,
                });
                assert_eq!(end, End::Full);
            }
        } else {
            let wish = Wish {
                whole: true,
                ..Wish::new(url)
            };
            rig.draw(1, 1, wish);
            assert_eq!(rig.end(1).1, End::Full);
        }
        let path = rig.path(1);
        drop(rig.host.take());
        assert!(fs::read(path).unwrap() == content(SEED, 0, SIZE));
    }
}
