use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

use crate::{
    api::{Api, Attachment, Creator, Message, Messages, Result, Rooms},
    cable::{Cable, Notifications},
    session_store::{self, SavedSession},
};

pub enum Command {
    SignIn { server: String, email: String, password: String, remember: bool },
    RestoreSession { server: String, email: String },
    ForgetRemembered,
    SignOut,
    Refresh { room: Option<u64>, revision: u64 },
    SelectRoom { room: Option<u64>, revision: u64 },
    Messages { room: u64, before: Option<u64> },
    Send { room: u64, id: String, body: String, file: Option<PathBuf> },
    Download { attachment: Attachment, target: PathBuf },
    JoinVoice(u64),
    CheckUpdates,
    DownloadUpdate { package: crate::update::UpdatePackage, target: PathBuf },
    Avatar { generation: u64, url: String, preview: bool },
}

pub enum Update {
    SignedIn { email: String, result: Result<SignIn> },
    SessionMissing,
    SignedOut(Result<()>),
    Refreshed { revision: u64, rooms: Result<Rooms> },
    RoomPage { room: u64, revision: u64, result: Result<Messages> },
    RoomMembers { room: u64, revision: u64, result: Result<Vec<Creator>> },
    Messages { room: u64, older: bool, result: Result<Messages> },
    Sent { room: u64, result: Result<Message> },
    Downloaded(Result<()>),
    CallStarted(Result<crate::voice::Call>),
    Updates(Result<Option<crate::update::UpdatePackage>>),
    InstallerSaved(Result<()>),
    Avatar { generation: u64, url: String, bitmap: Option<cpui::Bitmap> },
}

pub struct SignIn {
    pub origin: String,
    pub account: Creator,
    pub rooms: Rooms,
    pub remembered: bool,
    pub warning: Option<String>,
}

fn remember_session(client: &Api, email: &str) -> Result<SavedSession> {
    let token = client.session_token().ok_or("Campfire did not return a session to remember")?;
    let saved = SavedSession { origin: client.origin().to_owned(), email: email.to_owned(), token };
    session_store::save(&saved)?;
    Ok(saved)
}

fn forget_owned(session: &mut Option<SavedSession>) -> Result<()> {
    if let Some(saved) = session {
        session_store::remove(&saved.origin, &saved.email, Some(&saved.token))?;
        *session = None;
    }
    Ok(())
}

fn signed_in(api: &Option<Api>) -> Result<&Api> {
    api.as_ref().ok_or_else(|| "Sign-in required".to_owned())
}

fn publish(outbox: &Sender<Update>, notifications: &Notifications, update: Update) {
    if outbox.send(update).is_ok() {
        notifications.wake();
    }
}

type RoomLoad = Box<dyn FnOnce(&dyn Fn() -> bool) + Send>;

#[derive(Default)]
struct RoomQueue {
    active: usize,
    revision: Option<u64>,
    pending: Option<RoomLoad>,
}

#[derive(Default)]
struct RoomLoader(Arc<Mutex<RoomQueue>>);

impl RoomLoader {
    fn clear(&self) {
        let mut queue = self.0.lock().unwrap();
        queue.pending = None;
        queue.revision = None;
    }

    fn select(&self, revision: u64, load: impl FnOnce(&dyn Fn() -> bool) + Send + 'static) {
        let mut queue = self.0.lock().unwrap();
        queue.revision = Some(revision);
        if queue.pending.replace(Box::new(load)).is_some() || queue.active == 2 {
            return;
        }
        let concurrent = queue.active != 0;
        queue.active += 1;
        let shared = self.0.clone();
        thread::spawn(move || {
            // coalesce a burst for one frame before using the second network slot
            if concurrent {
                thread::sleep(std::time::Duration::from_millis(16));
            }
            loop {
                let (revision, load) = {
                    let mut queue = shared.lock().unwrap();
                    let Some(load) = queue.pending.take() else {
                        queue.active -= 1;
                        return;
                    };
                    (queue.revision, load)
                };
                load(&|| shared.lock().unwrap().revision == revision);
            }
        });
    }
}

impl Drop for RoomLoader {
    fn drop(&mut self) {
        self.clear();
    }
}

fn refresh_room(
    api: &Option<Api>,
    outbox: &Sender<Update>,
    notifications: &Notifications,
    room: u64,
    revision: u64,
    current: &dyn Fn() -> bool,
) {
    let result = signed_in(api).and_then(|client| client.messages(room, None));
    if !current() {
        return;
    }
    publish(outbox, notifications, Update::RoomPage { room, revision, result });
    let result = signed_in(api).and_then(|client| client.members(room));
    publish(outbox, notifications, Update::RoomMembers { room, revision, result });
}

pub fn start(notifications: Arc<Notifications>) -> (Sender<Command>, Receiver<Update>) {
    let (commands, inbox) = mpsc::channel();
    let (outbox, updates) = mpsc::channel();
    thread::spawn(move || {
        let loader = RoomLoader::default();
        let mut api: Option<Api> = None;
        let mut cable: Option<Cable> = None;
        let mut remembered_session = None;
        let mut restore_hint: Option<(String, String)> = None;
        while let Ok(command) = inbox.recv() {
            let update = match command {
                Command::SignIn { server, email, password, remember } => {
                    let result = Api::new(&server).and_then(|client| {
                        let account = client.sign_in(&email, &password)?;
                        let rooms = client.rooms()?;
                        let (remembered, warning) = if remember {
                            match remember_session(&client, &email) {
                                Ok(saved) => {
                                    remembered_session = Some(saved);
                                    (true, None)
                                }
                                Err(error) => (false, Some(error)),
                            }
                        } else {
                            let cleanup = session_store::remove(client.origin(), &email, None).err();
                            let had_restore =
                                restore_hint.as_ref().is_some_and(|(origin, account)| origin == client.origin() && account == &email);
                            (false, cleanup.filter(|_| had_restore))
                        };
                        cable = client.session_cookie().map(|cookie| Cable::start(client.origin(), cookie, notifications.clone()));
                        let origin = client.origin().to_owned();
                        api = Some(client);
                        Ok(SignIn { origin, account, rooms, remembered, warning })
                    });
                    Update::SignedIn { email, result }
                }
                Command::RestoreSession { server, email } => {
                    let result = (|| {
                        let client = Api::new(&server)?;
                        restore_hint = Some((client.origin().to_owned(), email.clone()));
                        let Some(saved) = session_store::load(client.origin(), &email)? else {
                            return Ok(None);
                        };
                        if !saved.matches(client.origin(), &email) {
                            return Ok(None);
                        }
                        let authenticated = client.restore_session(&saved.token).and_then(|user| client.rooms().map(|rooms| (user, rooms)));
                        let (account, rooms) = match authenticated {
                            Err(error) if error == crate::api::UNAUTHORIZED => {
                                session_store::remove(client.origin(), &email, Some(&saved.token))?;
                                return Ok(None);
                            }
                            result => result?,
                        };
                        let refreshed = client.session_token().as_deref().is_some_and(|token| token != saved.token);
                        let mut warning = None;
                        remembered_session = Some(saved);
                        if refreshed {
                            match remember_session(&client, &email) {
                                Ok(saved) => remembered_session = Some(saved),
                                Err(error) => {
                                    warning = Some(error);
                                    let _ = forget_owned(&mut remembered_session);
                                }
                            }
                        }
                        let remembered = warning.is_none();
                        cable = client.session_cookie().map(|cookie| Cable::start(client.origin(), cookie, notifications.clone()));
                        let origin = client.origin().to_owned();
                        api = Some(client);
                        Ok(Some(SignIn { origin, account, rooms, remembered, warning }))
                    })();
                    match result {
                        Ok(None) => Update::SessionMissing,
                        Ok(Some(sign_in)) => Update::SignedIn { email, result: Ok(sign_in) },
                        Err(error) => Update::SignedIn { email, result: Err(error) },
                    }
                }
                Command::ForgetRemembered => {
                    let _ = forget_owned(&mut remembered_session);
                    continue;
                }
                Command::SignOut => {
                    loader.clear();
                    drop(cable.take());
                    let local = forget_owned(&mut remembered_session);
                    let remote = api.take().map_or(Ok(()), |client| client.sign_out());
                    Update::SignedOut(match (local, remote) {
                        (Err(local), Err(remote)) => Err(format!("{local}. {remote}")),
                        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
                        (Ok(()), Ok(())) => Ok(()),
                    })
                }
                Command::SelectRoom { room, revision } => {
                    if let Some(cable) = &cable {
                        cable.select_room(room.unwrap_or(0));
                    }
                    if let Some(room) = room {
                        let client = api.clone();
                        let outbox = outbox.clone();
                        let notifications = notifications.clone();
                        loader.select(revision, move |current| {
                            refresh_room(&client, &outbox, &notifications, room, revision, current);
                        });
                    } else {
                        loader.clear();
                    }
                    continue;
                }
                Command::Refresh { room, revision } => {
                    let client = api.clone();
                    let outbox = outbox.clone();
                    let notifications = notifications.clone();
                    thread::spawn(move || {
                        if let Some(room) = room {
                            refresh_room(&client, &outbox, &notifications, room, revision, &|| true);
                        }
                        let rooms = signed_in(&client).and_then(Api::rooms);
                        publish(&outbox, &notifications, Update::Refreshed { revision, rooms });
                    });
                    continue;
                }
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
                Command::Avatar { generation, url, preview } => {
                    let client = api.clone();
                    let outbox = outbox.clone();
                    let notifications = notifications.clone();
                    thread::spawn(move || {
                        let bitmap = signed_in(&client).and_then(|client| client.image(&url, preview)).ok();
                        if outbox.send(Update::Avatar { generation, url, bitmap }).is_ok() {
                            notifications.wake();
                        }
                    });
                    continue;
                }
                Command::CheckUpdates | Command::DownloadUpdate { .. } => {
                    let outbox = outbox.clone();
                    let notifications = notifications.clone();
                    thread::spawn(move || {
                        let update = match command {
                            Command::CheckUpdates => Update::Updates(crate::update::check()),
                            Command::DownloadUpdate { package, target } => {
                                Update::InstallerSaved(crate::update::download(&package, &target))
                            }
                            _ => unreachable!(),
                        };
                        if outbox.send(update).is_ok() {
                            notifications.wake();
                        }
                    });
                    continue;
                }
            };
            if outbox.send(update).is_err() {
                break;
            }
            notifications.wake();
        }
    });
    (commands, updates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Barrier, time::Duration};

    #[test]
    fn only_the_last_waiting_room_is_loaded() {
        let loader = RoomLoader::default();
        let gate = Arc::new(Barrier::new(3));
        let (started, requests) = mpsc::channel();
        let (members, results) = mpsc::channel();
        for revision in 1..=64 {
            let gate = gate.clone();
            let started = started.clone();
            let members = members.clone();
            loader.select(revision, move |current| {
                started.send(revision).unwrap();
                if revision <= 2 {
                    gate.wait();
                }
                if current() {
                    members.send(revision).unwrap();
                }
            });
            if revision <= 2 {
                assert_eq!(requests.recv_timeout(Duration::from_secs(5)).unwrap(), revision);
            }
        }
        drop((started, members));
        gate.wait();
        assert_eq!(requests.iter().collect::<Vec<_>>(), [64]);
        assert_eq!(results.iter().collect::<Vec<_>>(), [64]);
    }

    #[test]
    fn clearing_a_selection_cancels_pending_and_follow_up_requests() {
        let loader = RoomLoader::default();
        let (started, requests) = mpsc::channel();
        let (follow_up, results) = mpsc::channel();
        let gate = Arc::new(Barrier::new(3));
        for revision in 1..=3 {
            let gate = gate.clone();
            let started = started.clone();
            let follow_up = follow_up.clone();
            loader.select(revision, move |current| {
                started.send(revision).unwrap();
                if revision <= 2 {
                    gate.wait();
                }
                follow_up.send(current()).unwrap();
            });
            if revision <= 2 {
                assert_eq!(requests.recv_timeout(Duration::from_secs(5)).unwrap(), revision);
            }
        }
        loader.clear();
        drop((started, follow_up));
        gate.wait();
        assert!(requests.recv().is_err());
        assert_eq!(results.iter().collect::<Vec<_>>(), [false, false]);
    }
}
