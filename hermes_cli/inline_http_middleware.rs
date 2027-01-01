//! Inline HTTP dispatch without intermediate tasks or body channels.
use std::io;

pub type Headers = Vec<(Vec<u8>, Vec<u8>)>;

#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Request { body: Vec<u8>, more: bool },
    Start { status: u16, headers: Headers },
    Body { body: Vec<u8>, more: bool },
    Other(String, Vec<u8>),
}

pub trait Channel {
    fn receive(&mut self) -> io::Result<Message>;
    fn send(&mut self, message: Message) -> io::Result<()>;
}

pub struct Response {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

pub enum Outcome {
    Served,
    Respond(Response),
}

type HeaderEdit<'a> = &'a mut dyn FnMut(u16, &mut Headers) -> io::Result<()>;

struct Forward<'a, 'b> {
    channel: &'a mut dyn Channel,
    replay: Option<Vec<u8>>,
    edit: Option<HeaderEdit<'b>>,
}

impl Channel for Forward<'_, '_> {
    fn receive(&mut self) -> io::Result<Message> {
        if let Some(body) = self.replay.take() {
            Ok(Message::Request { body, more: false })
        } else {
            self.channel.receive()
        }
    }

    fn send(&mut self, mut message: Message) -> io::Result<()> {
        if let Message::Start { status, headers } = &mut message {
            if let Some(edit) = &mut self.edit {
                edit(*status, headers)?;
            }
        }
        self.channel.send(message)
    }
}

type App<'a> = dyn FnMut(&mut dyn Channel) -> io::Result<()> + 'a;

pub struct InlineNext<'a> {
    app: &'a mut App<'a>,
    channel: &'a mut dyn Channel,
    called: bool,
    served: bool,
    body: Option<Vec<u8>>,
}

impl InlineNext<'_> {
    /// Buffer only when a gate needs to inspect the body. Pass the route's size cap.
    pub fn body(&mut self, limit: usize) -> io::Result<&[u8]> {
        if self.called {
            return Err(io::Error::other("request already forwarded"));
        }
        if self.body.is_none() {
            let mut data = Vec::new();
            loop {
                let Message::Request { body, more } = self.channel.receive()? else {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "request interrupted",
                    ));
                };
                if body.len() > limit.saturating_sub(data.len()) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "request body too large",
                    ));
                }
                data.extend(body);
                if !more {
                    break;
                }
            }
            self.body = Some(data);
        }
        let data = self.body.as_deref().unwrap_or_default();
        if data.len() > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "request body too large",
            ));
        }
        Ok(data)
    }

    pub fn call_next(&mut self) -> io::Result<Outcome> {
        self.run(None)
    }

    fn run(&mut self, edit: Option<HeaderEdit<'_>>) -> io::Result<Outcome> {
        if self.called {
            return Err(io::Error::other("duplicate HTTP dispatch"));
        }
        self.called = true;
        let mut forwarding = Forward {
            channel: &mut *self.channel,
            replay: self.body.take(),
            edit,
        };
        (self.app)(&mut forwarding)?;
        self.served = true;
        Ok(Outcome::Served)
    }
}

/// Capture the gate's profile context by value before entering the handler.
pub fn serve_with_headers<C>(
    next: &mut InlineNext<'_>,
    context: C,
    mut edit: impl FnMut(&C, u16, &mut Headers) -> io::Result<()>,
) -> io::Result<Outcome> {
    next.run(Some(&mut |status, headers| edit(&context, status, headers)))
}

pub fn inline_http_middleware(
    scope: &str,
    channel: &mut dyn Channel,
    mut app: impl FnMut(&mut dyn Channel) -> io::Result<()>,
    dispatch: impl FnOnce(&mut InlineNext<'_>) -> io::Result<Outcome>,
) -> io::Result<()> {
    if scope != "http" {
        return app(channel);
    }
    let mut next = InlineNext {
        app: &mut app,
        channel,
        called: false,
        served: false,
        body: None,
    };
    match dispatch(&mut next)? {
        Outcome::Served if next.served => Ok(()),
        Outcome::Served => Err(io::Error::other("request has not been served")),
        Outcome::Respond(_) if next.called => Err(io::Error::other("response already sent")),
        Outcome::Respond(response) => {
            next.channel.send(Message::Start {
                status: response.status,
                headers: response.headers,
            })?;
            next.channel.send(Message::Body {
                body: response.body,
                more: false,
            })
        }
    }
}

crate::native::inputs::required! {
    Message {
        status,
        type_field ["type"],
    }
    Scope {
        type_field ["type"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct Pipe(VecDeque<Message>, Vec<Message>);
    impl Channel for Pipe {
        fn receive(&mut self) -> io::Result<Message> {
            self.0.pop_front().ok_or_else(|| io::Error::other("empty"))
        }
        fn send(&mut self, msg: Message) -> io::Result<()> {
            self.1.push(msg);
            Ok(())
        }
    }

    #[test]
    fn body_is_replayed_once_and_header_edit_uses_gate_context() -> io::Result<()> {
        let mut pipe = Pipe::default();
        pipe.0.push_back(Message::Request {
            body: vec![1],
            more: true,
        });
        pipe.0.push_back(Message::Request {
            body: vec![2],
            more: false,
        });
        inline_http_middleware(
            "http",
            &mut pipe,
            |io| {
                assert_eq!(
                    io.receive()?,
                    Message::Request {
                        body: vec![1, 2],
                        more: false
                    }
                );
                assert!(io.receive().is_err());
                io.send(Message::Start {
                    status: 200,
                    headers: vec![],
                })
            },
            |next| {
                assert_eq!(next.body(2)?, &[1, 2]);
                serve_with_headers(next, "gate", |profile, _, headers| {
                    headers.push((b"x-profile".to_vec(), profile.as_bytes().to_vec()));
                    Ok(())
                })
            },
        )?;
        assert_eq!(
            pipe.1,
            vec![Message::Start {
                status: 200,
                headers: vec![(b"x-profile".to_vec(), b"gate".to_vec())]
            }]
        );
        Ok(())
    }

    #[test]
    fn refusing_a_second_response_does_not_duplicate_the_body() {
        let mut pipe = Pipe::default();
        let result = inline_http_middleware(
            "http",
            &mut pipe,
            |io| {
                io.send(Message::Body {
                    body: vec![],
                    more: false,
                })
            },
            |next| {
                next.call_next()?;
                Ok(Outcome::Respond(Response {
                    status: 401,
                    headers: vec![],
                    body: vec![],
                }))
            },
        );
        assert!(result.is_err());
        assert_eq!(pipe.1.len(), 1);
    }
}
