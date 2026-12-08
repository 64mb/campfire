#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod cable;
mod voice;
mod worker;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Receiver, Sender},
    },
    time::{Duration, Instant},
};

use api::{Attachment, Message, Room, Rooms};
use cable::Notifications;
use cpui::{App, FileDialog, Options, Ui};
use uuid::Uuid;
use worker::{Command, Update};

type Draft = (String, Option<PathBuf>);

struct Desktop {
    commands: Sender<Command>,
    updates: Receiver<Update>,
    notifications: Arc<Notifications>,
    email: String,
    password: String,
    signed_in: bool,
    busy: bool,
    refreshing: bool,
    error: Option<String>,
    rooms: Vec<Room>,
    room: Option<u64>,
    latest: Vec<Message>,
    older: Vec<Message>,
    before: Option<u64>,
    next_poll: Instant,
    draft: String,
    file: Option<PathBuf>,
    drafts: std::collections::HashMap<u64, Draft>,
    retry: Option<(u64, String, Option<PathBuf>, Uuid)>,
    download: Option<Attachment>,
    call: Option<voice::Call>,
}

impl Desktop {
    fn new() -> Self {
        let notifications = Arc::new(Notifications::default());
        let (commands, updates) = worker::start(notifications.clone());
        Self {
            commands,
            updates,
            notifications,
            email: String::new(),
            password: String::new(),
            signed_in: false,
            busy: false,
            refreshing: false,
            error: None,
            rooms: Vec::new(),
            room: None,
            latest: Vec::new(),
            older: Vec::new(),
            before: None,
            next_poll: Instant::now(),
            draft: String::new(),
            file: None,
            drafts: Default::default(),
            retry: None,
            download: None,
            call: None,
        }
    }

    fn enqueue(&mut self, command: Command) -> bool {
        if self.commands.send(command).is_ok() {
            return true;
        }
        self.error = Some("Campfire's network worker stopped. Restart the app.".into());
        false
    }

    fn run(&mut self, command: Command) {
        self.error = None;
        self.busy = self.enqueue(command);
    }

    fn open_room(&mut self, room: Option<u64>) {
        if self.room == room {
            return;
        }
        if let Some(previous) = self.room {
            let draft = (std::mem::take(&mut self.draft), self.file.take());
            if !draft.0.is_empty() || draft.1.is_some() {
                self.drafts.insert(previous, draft);
            }
        }
        self.room = room;
        self.enqueue(Command::SelectRoom(room));
        self.latest.clear();
        self.older.clear();
        self.before = None;
        self.retry = None;
        (self.draft, self.file) = room.and_then(|id| self.drafts.remove(&id)).unwrap_or_default();
        if let Some(room) = room {
            self.run(Command::Messages { room, before: None });
        }
    }

    fn update_rooms(&mut self, data: Rooms) {
        self.rooms = data.rooms.into_iter().filter(|room| room.involvement.as_deref() != Some("invisible")).collect();
        if let Some(call) = &self.call
            && !self.rooms.iter().any(|room| room.id == call.room)
        {
            call.leave();
        }
        if !self.rooms.iter().any(|room| Some(room.id) == self.room) {
            let next = data
                .last_room_id
                .filter(|id| self.rooms.iter().any(|room| room.id == *id))
                .or_else(|| self.rooms.first().map(|room| room.id));
            self.open_room(next);
        }
    }

    fn receive(&mut self) {
        while let Ok(update) = self.updates.try_recv() {
            match update {
                Update::SignedIn(result) => {
                    self.busy = false;
                    match result {
                        Ok(rooms) => {
                            self.signed_in = true;
                            self.update_rooms(rooms);
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Update::SignedOut(result) => {
                    self.busy = false;
                    self.signed_in = false;
                    self.rooms.clear();
                    self.open_room(None);
                    self.drafts.clear();
                    self.error = result.err();
                }
                Update::Rooms(result) => {
                    self.refreshing = false;
                    if let Ok(rooms) = result {
                        self.update_rooms(rooms);
                    }
                }
                Update::Messages { room, older, result } => {
                    if self.room != Some(room) {
                        continue;
                    }
                    self.busy = false;
                    match result {
                        Ok(page) if older => {
                            self.before = page.before;
                            let mut messages = page.messages;
                            messages.append(&mut self.older);
                            self.older = messages;
                        }
                        Ok(page) => {
                            if self.older.is_empty() {
                                self.before = page.before;
                            } else if let Some(prefix) =
                                page.messages.first().and_then(|first| self.latest.iter().position(|old| old.id == first.id))
                            {
                                self.older.extend(self.latest.drain(..prefix));
                            } else {
                                self.older.clear();
                                self.before = page.before;
                            }
                            self.latest = page.messages;
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Update::Sent { room, result } => {
                    self.busy = false;
                    match result {
                        Ok(message) if self.room == Some(room) => {
                            if !self.latest.iter().any(|current| current.id == message.id) {
                                self.latest.push(message);
                            }
                            self.draft.clear();
                            self.file = None;
                            self.retry = None;
                        }
                        Ok(_) => {}
                        Err(error) => self.error = Some(error),
                    }
                }
                Update::Downloaded(result) => {
                    self.busy = false;
                    self.error = result.err();
                }
                Update::CallStarted(result) => {
                    self.busy = false;
                    match result {
                        Ok(call) => self.call = Some(call),
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
    }

    fn submit(&mut self, room: u64) {
        if self.draft.trim().is_empty() && self.file.is_none() {
            return;
        }
        let id = self
            .retry
            .as_ref()
            .filter(|(old_room, body, file, _)| *old_room == room && *body == self.draft && *file == self.file)
            .map_or_else(Uuid::new_v4, |(_, _, _, id)| *id);
        self.retry = Some((room, self.draft.clone(), self.file.clone(), id));
        self.run(Command::Send { room, id: id.to_string(), body: self.draft.clone(), file: self.file.clone() });
    }

    fn sign_in(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().gap(12).p(24).children(|ui| {
            ui.heading("Sign in to Campfire");
            ui.text("campfire.64mb.ru").muted();
            ui.text_input(&mut self.email).placeholder("Email");
            let enter = ui.text_input(&mut self.password).placeholder("Password").password().submitted();
            let ready = !self.busy && !self.email.trim().is_empty() && !self.password.is_empty();
            let clicked = ui.button("Sign in").primary().disabled(!ready).clicked();
            if ready && (clicked || enter) {
                let password = std::mem::take(&mut self.password);
                self.run(Command::SignIn { email: self.email.trim().to_owned(), password });
            }
            if let Some(error) = &self.error {
                ui.text(error);
            }
        });
    }

    fn chat(&mut self, ui: &mut Ui<'_>) {
        let mut open = None;
        let mut save = None;
        ui.row().fill().gap(14).p(16).children(|ui| {
            ui.column().w(180).h_fill().gap(8).children(|ui| {
                ui.heading("Campfire");
                ui.scroll().fill().gap(4).children(|ui| {
                    for room in &self.rooms {
                        let button = ui.button(&room.name).w_fill().disabled(self.busy || self.refreshing);
                        if (if self.room == Some(room.id) { button.primary() } else { button }).clicked() {
                            open = Some(room.id);
                        }
                    }
                });
                if ui.button("Sign out").disabled(self.busy || self.refreshing).clicked() {
                    self.call = None;
                    self.run(Command::SignOut);
                }
            });
            ui.column().fill().gap(8).children(|ui| {
                if let Some(error) = &self.error {
                    ui.text(error);
                }
                let Some(room) = self.room else {
                    ui.text("No rooms available");
                    return;
                };
                if let Some(info) = self.rooms.iter().find(|item| item.id == room) {
                    ui.heading(&info.name);
                }
                let locked = self.busy || self.refreshing;
                self.voice_controls(ui, room, locked);
                let mut load_older = false;
                ui.scroll().fill().gap(8).stick_to_end().children(|ui| {
                    if self.before.is_some() && ui.button("Load older messages").disabled(locked).clicked() {
                        load_older = true;
                    }
                    for message in self.older.iter().chain(&self.latest) {
                        ui.text(if message.edited { format!("{} · edited", message.creator.name) } else { message.creator.name.clone() })
                            .muted();
                        ui.text(&message.body.plain_text);
                        if let Some(file) = &message.attachment
                            && ui.button(&file.filename).disabled(locked).clicked()
                        {
                            save = Some(file.clone());
                        }
                    }
                });
                if load_older {
                    self.run(Command::Messages { room, before: self.before });
                }
                let draft = ui.text_input(&mut self.draft).placeholder("Message").multiline(3);
                drop(if self.busy { draft.read_only() } else { draft });
                ui.row().gap(8).children(|ui| {
                    if ui.button("Attach file").disabled(locked).clicked() {
                        ui.show_file_dialog("upload", FileDialog::open_file());
                    }
                    if self.file.is_some() && ui.button("Remove attachment").disabled(locked).clicked() {
                        self.file = None;
                    }
                    if ui.button("Send").primary().disabled(locked || (self.draft.trim().is_empty() && self.file.is_none())).clicked() {
                        self.submit(room);
                    }
                });
                if let Some(file) = &self.file {
                    ui.text(file.file_name().unwrap_or_default().to_string_lossy());
                }
            });
        });
        if let Some(room) = open {
            self.open_room(Some(room));
        }
        if let Some(attachment) = save {
            let filename = attachment.filename.rsplit(['/', '\\']).next().unwrap_or("attachment");
            ui.show_file_dialog("download", FileDialog::save_file().file_name(filename));
            self.download = Some(attachment);
        }
        if let Some([path]) = ui.file_dialog_result("upload") {
            self.file = Some(path.clone());
        }
        if let Some([target]) = ui.file_dialog_result("download")
            && let Some(attachment) = self.download.take()
        {
            self.run(Command::Download { attachment, target: target.clone() });
        }
    }
}

impl Desktop {
    fn voice_controls(&mut self, ui: &mut Ui<'_>, room: u64, locked: bool) {
        ui.row().gap(8).children(|ui| {
            if let Some(call) = &self.call {
                let status = call.status();
                ui.text(if call.leaving() {
                    "Leaving voice…"
                } else if matches!(status, voice::CallStatus::Connected) {
                    "In voice"
                } else {
                    "Connecting to voice…"
                });
                if call.room != room
                    && let Some(room) = self.rooms.iter().find(|room| room.id == call.room)
                {
                    ui.text(&room.name).muted();
                }
                if ui
                    .button(if call.muted() { "Unmute" } else { "Mute" })
                    .disabled(call.leaving() || !matches!(status, voice::CallStatus::Connected))
                    .clicked()
                {
                    call.toggle_mute();
                }
                if ui.button("Leave call").disabled(call.leaving()).clicked() {
                    call.leave();
                }
            } else if ui.button("Join voice").disabled(locked).clicked() {
                self.run(Command::JoinVoice(room));
            }
        });
    }
}

impl App for Desktop {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.notifications.waker.get_or_init(|| ui.waker());
        self.receive();
        if let Some(call) = &self.call
            && let voice::CallStatus::Ended(error) = call.status()
        {
            self.call = None;
            if error.is_some() {
                self.error = error;
            }
        }
        if self.signed_in {
            self.chat(ui);
            if !self.busy && !self.refreshing && (self.notifications.take_invalidation() || self.next_poll <= Instant::now()) {
                self.next_poll = Instant::now() + Duration::from_secs(30);
                self.refreshing = self.enqueue(Command::Rooms);
                if let Some(room) = self.room {
                    self.busy = self.enqueue(Command::Messages { room, before: None });
                }
            }
        } else {
            self.sign_in(ui);
        }
        if self.signed_in && !self.busy && !self.refreshing {
            ui.request_repaint_after(self.next_poll.saturating_duration_since(Instant::now()));
        }
    }
}

fn main() -> Result<(), cpui::Error> {
    cpui::run(Options::new("Campfire").size(1024, 720).min_size(560, 420), Desktop::new())
}
