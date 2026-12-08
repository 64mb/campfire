use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

use crate::{
    api::{Api, Attachment, Message, Messages, Result, Rooms},
    cable::{Cable, Notifications},
};

pub enum Command {
    SignIn { email: String, password: String },
    SignOut,
    Rooms,
    SelectRoom(Option<u64>),
    Messages { room: u64, before: Option<u64> },
    Send { room: u64, id: String, body: String, file: Option<PathBuf> },
    Download { attachment: Attachment, target: PathBuf },
    JoinVoice(u64),
}

pub enum Update {
    SignedIn(Result<Rooms>),
    SignedOut(Result<()>),
    Rooms(Result<Rooms>),
    Messages { room: u64, older: bool, result: Result<Messages> },
    Sent { room: u64, result: Result<Message> },
    Downloaded(Result<()>),
    CallStarted(Result<crate::voice::Call>),
}

fn signed_in(api: &Option<Api>) -> Result<&Api> {
    api.as_ref().ok_or_else(|| "Sign-in required".to_owned())
}

pub fn start(notifications: Arc<Notifications>) -> (Sender<Command>, Receiver<Update>) {
    let (commands, inbox) = mpsc::channel();
    let (outbox, updates) = mpsc::channel();
    thread::spawn(move || {
        let mut api: Option<Api> = None;
        let mut cable: Option<Cable> = None;
        while let Ok(command) = inbox.recv() {
            let update = match command {
                Command::SignIn { email, password } => {
                    let result = Api::new().and_then(|client| {
                        client.sign_in(&email, &password)?;
                        let rooms = client.rooms()?;
                        cable = client.session_cookie().map(|cookie| Cable::start(client.origin(), cookie, notifications.clone()));
                        api = Some(client);
                        Ok(rooms)
                    });
                    Update::SignedIn(result)
                }
                Command::SignOut => {
                    drop(cable.take());
                    Update::SignedOut(api.take().map_or(Ok(()), |client| client.sign_out()))
                }
                Command::SelectRoom(room) => {
                    if let Some(cable) = &cable {
                        cable.select_room(room.unwrap_or(0));
                    }
                    continue;
                }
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
                Command::JoinVoice(room) => Update::CallStarted(
                    signed_in(&api).map(|client| crate::voice::Call::start(client.clone(), room, notifications.clone())),
                ),
            };
            if outbox.send(update).is_err() {
                break;
            }
            notifications.wake();
        }
    });
    (commands, updates)
}
