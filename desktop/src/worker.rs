use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

use crate::api::{Api, Attachment, Message, Messages, Result, Rooms};

pub enum Command {
    SignIn { email: String, password: String },
    SignOut,
    Rooms,
    Messages { room: u64, before: Option<u64> },
    Send { room: u64, id: String, body: String, file: Option<PathBuf> },
    Download { attachment: Attachment, target: PathBuf },
}

pub enum Update {
    SignedIn(Result<Rooms>),
    SignedOut(Result<()>),
    Rooms(Result<Rooms>),
    Messages { room: u64, older: bool, result: Result<Messages> },
    Sent { room: u64, result: Result<Message> },
    Downloaded(Result<()>),
}

fn signed_in(api: &Option<Api>) -> Result<&Api> {
    api.as_ref().ok_or_else(|| "Sign-in required".to_owned())
}

pub fn start() -> (Sender<Command>, Receiver<Update>) {
    let (commands, inbox) = mpsc::channel();
    let (outbox, updates) = mpsc::channel();
    thread::spawn(move || {
        let mut api: Option<Api> = None;
        while let Ok(command) = inbox.recv() {
            let update = match command {
                Command::SignIn { email, password } => {
                    let result = Api::new().and_then(|client| {
                        client.sign_in(&email, &password)?;
                        let rooms = client.rooms()?;
                        api = Some(client);
                        Ok(rooms)
                    });
                    Update::SignedIn(result)
                }
                Command::SignOut => Update::SignedOut(api.take().map_or(Ok(()), |client| client.sign_out())),
                Command::Rooms => Update::Rooms(signed_in(&api).and_then(Api::rooms)),
                Command::Messages { room, before } => Update::Messages {
                    room,
                    older: before.is_some(),
                    result: signed_in(&api).and_then(|client| client.messages(room, before)),
                },
                Command::Send { room, id, body, file } => {
                    Update::Sent { room, result: signed_in(&api).and_then(|client| client.send(room, &id, &body, file.as_deref())) }
                }
                Command::Download { attachment, target } => {
                    Update::Downloaded(signed_in(&api).and_then(|client| client.download(&attachment, &target)))
                }
            };
            if outbox.send(update).is_err() {
                break;
            }
        }
    });
    (commands, updates)
}
