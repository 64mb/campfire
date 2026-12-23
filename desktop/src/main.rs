#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod cable;
mod preferences;
mod session_store;
mod update;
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

use api::{Attachment, Creator, Message, Messages, Room, Rooms};
use cable::Notifications;
use cpui::{App, Appearance, Bitmap, Color, FileDialog, IconName, Options, Theme, Ui};
use uuid::Uuid;
use worker::{Command, Update};

type Draft = (String, Option<PathBuf>);

const LOADER_DELAY: Duration = Duration::from_millis(180);
const LOADER_MINIMUM: Duration = Duration::from_millis(220);

#[derive(Default)]
struct RoomHistory {
    latest: Vec<Message>,
    older: Vec<Message>,
    before: Option<u64>,
    members: Vec<Creator>,
}

#[derive(Default)]
struct DesktopUpdates {
    busy: bool,
    available: Option<update::UpdatePackage>,
    notice: Option<String>,
}

struct Desktop {
    commands: Sender<Command>,
    updates: Receiver<Update>,
    notifications: Arc<Notifications>,
    server: String,
    email: String,
    account_email: String,
    save_login_at: Option<Instant>,
    login_fields_dirty: bool,
    close_after_save_error: bool,
    account: Option<Creator>,
    avatars: std::collections::HashMap<String, Option<Bitmap>>,
    avatar_jobs: usize,
    generation: u64,
    password: String,
    remember_session: bool,
    restore_pending: bool,
    signed_in: bool,
    busy: bool,
    refreshing: bool,
    selecting_room: bool,
    revision: u64,
    show_rooms: bool,
    error: Option<String>,
    room_error: Option<String>,
    rooms: Vec<Room>,
    room: Option<u64>,
    room_cache: std::collections::HashMap<u64, RoomHistory>,
    members: Vec<Creator>,
    room_loading_since: Option<Instant>,
    spinner_since: Option<Instant>,
    delayed_page: Option<Messages>,
    latest: Vec<Message>,
    pending_latest: Option<Messages>,
    older: Vec<Message>,
    before: Option<u64>,
    next_poll: Instant,
    draft: String,
    file: Option<PathBuf>,
    drafts: std::collections::HashMap<u64, Draft>,
    retry: Option<(u64, String, Option<PathBuf>, Uuid)>,
    download: Option<Attachment>,
    call: Option<voice::Call>,
    desktop_updates: DesktopUpdates,
}

impl Desktop {
    fn new() -> Self {
        let notifications = Arc::new(Notifications::default());
        let (commands, updates) = worker::start(notifications.clone());
        let saved = preferences::Preferences::load();
        Self {
            commands,
            updates,
            notifications,
            server: saved.server,
            email: saved.email,
            account_email: String::new(),
            save_login_at: None,
            login_fields_dirty: false,
            close_after_save_error: false,
            account: None,
            avatars: Default::default(),
            avatar_jobs: 0,
            generation: 0,
            password: String::new(),
            remember_session: saved.remember_session,
            restore_pending: saved.remember_session,
            signed_in: false,
            busy: false,
            refreshing: false,
            selecting_room: false,
            revision: 0,
            show_rooms: true,
            error: None,
            room_error: None,
            rooms: Vec::new(),
            room: None,
            room_cache: Default::default(),
            members: Vec::new(),
            room_loading_since: None,
            spinner_since: None,
            delayed_page: None,
            latest: Vec::new(),
            pending_latest: None,
            older: Vec::new(),
            before: None,
            next_poll: Instant::now(),
            draft: String::new(),
            file: None,
            drafts: Default::default(),
            retry: None,
            download: None,
            call: None,
            desktop_updates: DesktopUpdates::default(),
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
        if self.selecting_room || self.delayed_page.is_some() {
            self.next_poll = Instant::now();
        }
        self.advance_revision();
        self.pending_latest = None;
        self.busy = self.enqueue(command);
    }

    fn advance_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.selecting_room = false;
        self.delayed_page = None;
    }

    fn accepts_room_update(&self, room: u64, revision: u64) -> bool {
        self.signed_in && self.room == Some(room) && self.revision == revision
    }

    fn open_room(&mut self, room: Option<u64>) {
        if self.room == room {
            return;
        }
        let cached = room.and_then(|id| self.room_cache.remove(&id));
        if let Some(previous) = self.room {
            let draft = (std::mem::take(&mut self.draft), self.file.take());
            if !draft.0.is_empty() || draft.1.is_some() {
                self.drafts.insert(previous, draft);
            }
            if self.room_loading_since.is_none() && self.room_error.is_none() {
                if self.room_cache.len() >= 16 {
                    self.room_cache.clear();
                }
                self.room_cache.insert(
                    previous,
                    RoomHistory {
                        latest: std::mem::take(&mut self.latest),
                        older: std::mem::take(&mut self.older),
                        before: self.before,
                        members: std::mem::take(&mut self.members),
                    },
                );
            }
        }
        self.room = room;
        self.advance_revision();
        self.selecting_room = self.enqueue(Command::SelectRoom { room, revision: self.revision }) && room.is_some();
        self.room_error = None;
        self.room_loading_since = (room.is_some() && cached.is_none()).then(Instant::now);
        self.spinner_since = None;
        let history = cached.unwrap_or_default();
        self.latest = history.latest;
        self.older = history.older;
        self.before = history.before;
        self.members = history.members;
        self.pending_latest = None;
        self.retry = None;
        self.next_poll = Instant::now() + Duration::from_secs(30);
        (self.draft, self.file) = room.and_then(|id| self.drafts.remove(&id)).unwrap_or_default();
    }

    fn expire_session(&mut self) {
        self.signed_in = false;
        self.call = None;
        self.open_room(None);
        self.room_cache.clear();
        self.drafts.clear();
        self.run(Command::SignOut);
    }

    fn finish_room_page(&mut self, page: Messages) {
        self.room_error = None;
        self.room_loading_since = None;
        self.spinner_since = None;
        self.delayed_page = None;
        self.apply_page(page, false);
    }

    fn queue_avatars(&mut self) {
        if self.avatar_jobs >= 2 {
            return;
        }
        if self.avatars.len() >= 160 {
            self.avatars.clear();
        }
        let account = self.account.iter().filter_map(|person| person.avatar_url.as_deref()).map(|url| (url, false));
        let previews = self
            .latest
            .iter()
            .rev()
            .chain(self.older.iter().rev())
            .filter_map(|message| message.attachment.as_ref().filter(|file| file.has_image_preview()))
            .take(36)
            .map(|file| (file.url.as_str(), true));
        let people = self
            .members
            .iter()
            .take(24)
            .chain(self.latest.iter().rev().take(30).map(|message| &message.creator))
            .filter_map(|person| person.avatar_url.as_deref())
            .map(|url| (url, false));
        let urls = account
            .chain(previews)
            .chain(people)
            .filter(|(url, _)| !url.is_empty() && !self.avatars.contains_key(*url))
            .map(|(url, preview)| (url.to_owned(), preview))
            .collect::<Vec<_>>();
        for (url, preview) in urls {
            if self.avatar_jobs >= 2 {
                break;
            }
            if !self.avatars.contains_key(&url) {
                self.avatars.insert(url.clone(), None);
                if self.enqueue(Command::Avatar { generation: self.generation, url, preview }) {
                    self.avatar_jobs += 1;
                }
            }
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
        // switching rooms also caches the previous room, so prune after [open_room]
        let visible = |id: &u64| self.rooms.iter().any(|room| room.id == *id);
        self.room_cache.retain(|id, _| visible(id));
        self.drafts.retain(|id, _| visible(id));
    }

    fn apply_page(&mut self, page: Messages, older: bool) {
        if older {
            self.before = page.before;
            let mut messages = page.messages;
            messages.append(&mut self.older);
            self.older = messages;
            return;
        }
        if self.older.is_empty() || page.messages.is_empty() || page.before.is_none() {
            self.older.clear();
            self.before = page.before;
        } else {
            let first = page.messages[0].id;
            if let Some(index) = self.older.iter().position(|message| message.id == first) {
                self.older.truncate(index);
                if self.older.is_empty() {
                    self.before = page.before;
                }
            } else if let Some(prefix) = self.latest.iter().position(|message| message.id == first) {
                self.older.extend(self.latest.drain(..prefix));
            } else {
                self.pending_latest = Some(page);
                return;
            }
        }
        self.pending_latest = None;
        self.latest = page.messages;
    }

    fn receive(&mut self) {
        while let Ok(update) = self.updates.try_recv() {
            match update {
                Update::SignedIn { email, result } => {
                    self.busy = false;
                    match result {
                        Ok(worker::SignIn { origin: server, account, rooms, remembered, mut warning }) => {
                            self.signed_in = true;
                            self.remember_session = remembered;
                            self.account = Some(account);
                            self.server.clone_from(&server);
                            self.email.clone_from(&email);
                            self.account_email = email.clone();
                            if let Err(error) = (preferences::Preferences {
                                server,
                                email,
                                dark: preferences::Preferences::load().dark,
                                remember_session: remembered,
                            })
                            .save()
                            {
                                if remembered {
                                    self.remember_session = false;
                                    self.enqueue(Command::ForgetRemembered);
                                }
                                warning = Some(format!("Could not save your sign-in settings: {error}"));
                            }
                            self.update_rooms(rooms);
                            self.error = warning;
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Update::SessionMissing => {
                    self.busy = false;
                    self.remember_session = false;
                    let mut saved = preferences::Preferences::load();
                    saved.remember_session = false;
                    let _ = saved.save();
                }
                Update::SignedOut(result) => {
                    self.busy = false;
                    self.signed_in = false;
                    self.account_email.clear();
                    self.email.clear();
                    self.save_login_at = None;
                    self.login_fields_dirty = false;
                    self.remember_session = false;
                    let mut saved = preferences::Preferences::load();
                    saved.email.clear();
                    saved.remember_session = false;
                    let cleanup = saved.save().err().map(|error| format!("Could not clear the remembered email: {error}"));
                    self.rooms.clear();
                    self.open_room(None);
                    self.drafts.clear();
                    self.room_cache.clear();
                    self.account = None;
                    self.avatars.clear();
                    self.avatar_jobs = 0;
                    self.generation = self.generation.wrapping_add(1);
                    self.error = cleanup.or_else(|| result.err());
                }
                Update::Refreshed { revision, rooms } => {
                    self.refreshing = false;
                    if revision != self.revision || !self.signed_in {
                        self.next_poll = Instant::now();
                        continue;
                    }
                    match rooms {
                        Ok(rooms) => self.update_rooms(rooms),
                        Err(error) if error == api::UNAUTHORIZED => self.expire_session(),
                        Err(_) => {}
                    }
                }
                Update::RoomPage { room, revision, result } => {
                    if !self.accepts_room_update(room, revision) {
                        continue;
                    }
                    match result {
                        Ok(page) if self.spinner_since.is_some_and(|shown| shown.elapsed() < LOADER_MINIMUM) => {
                            self.delayed_page = Some(page);
                        }
                        Ok(page) => self.finish_room_page(page),
                        Err(error) if error == api::UNAUTHORIZED => self.expire_session(),
                        Err(error) if self.room_loading_since.is_some() && self.delayed_page.is_none() => {
                            self.room_loading_since = None;
                            self.spinner_since = None;
                            self.room_error = Some(error);
                        }
                        Err(_) => {}
                    }
                }
                Update::RoomMembers { room, revision, result } => {
                    if self.accepts_room_update(room, revision) {
                        self.selecting_room = false;
                        match result {
                            Ok(members) => self.members = members,
                            Err(error) if error == api::UNAUTHORIZED => self.expire_session(),
                            Err(_) => {}
                        }
                    }
                }
                Update::Messages { room, older, result } => {
                    if self.room != Some(room) {
                        continue;
                    }
                    self.busy = false;
                    match result {
                        Ok(page) => self.apply_page(page, older),
                        Err(error) if error == api::UNAUTHORIZED => self.expire_session(),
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
                        Err(error) if error == api::UNAUTHORIZED => self.expire_session(),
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
                Update::Updates(result) => {
                    self.desktop_updates.busy = false;
                    match result {
                        Ok(available) => self.desktop_updates.available = available,
                        Err(error) => self.desktop_updates.notice = Some(error),
                    }
                }
                Update::Avatar { generation, url, bitmap } => {
                    if generation == self.generation {
                        self.avatar_jobs = self.avatar_jobs.saturating_sub(1);
                        self.avatars.insert(url, bitmap);
                    }
                }
                Update::InstallerSaved(result) => {
                    self.desktop_updates.busy = false;
                    if result.is_err() {
                        self.desktop_updates.available = None;
                    }
                    self.desktop_updates.notice =
                        Some(result.err().unwrap_or_else(|| "Installer verified and saved. Close Campfire before installing.".into()));
                }
            }
        }
    }

    fn upload_dialog_key(&self) -> (&'static str, u64, Option<u64>) {
        ("upload", self.generation, self.room)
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
        let (_, height) = ui.window_size();
        ui.scroll().fill().bg_muted().children(|ui| {
            ui.column().w_fill().min_h(height).items_center().justify_center().p(24).children(|ui| {
                ui.column().w_fill().max_w(420).gap(8).p(24).rounded_lg().bordered().bg_surface().children(|ui| self.sign_in_form(ui));
            });
        });
    }

    fn sign_in_form(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                brand_mark(ui);
                ui.heading("Sign in to Campfire");
                ui.spacer();
                theme_button(ui);
            });
            ui.text("Server URL");
            let server_changed = ui
                .text_input(&mut self.server)
                .icon(IconName::Globe)
                .placeholder("https://chat.example.com")
                .when(self.busy, |input| input.read_only())
                .changed();
            ui.text("Email");
            let email_changed = ui
                .text_input(&mut self.email)
                .icon(IconName::Mail)
                .placeholder("you@example.com")
                .when(self.busy, |input| input.read_only())
                .changed();
            if server_changed || email_changed {
                self.remember_session = false;
                self.login_fields_dirty = true;
                self.close_after_save_error = false;
                self.save_login_at = Some(Instant::now() + Duration::from_millis(300));
                ui.request_repaint_after(Duration::from_millis(300));
            }
            ui.text("Password");
            let enter = ui
                .text_input(&mut self.password)
                .icon(IconName::Lock)
                .placeholder("Password")
                .password()
                .revealable()
                .when(self.busy, |input| input.read_only())
                .submitted();
            ui.checkbox(&mut self.remember_session, "Stay signed in").disabled(self.busy);
            let ready = !self.busy && !self.server.trim().is_empty() && !self.email.trim().is_empty() && !self.password.is_empty();
            let clicked = ui.button("Sign in").icon(IconName::LogIn).primary().w_fill().loading(self.busy).disabled(!ready).clicked();
            if ready && (clicked || enter) {
                let password = std::mem::take(&mut self.password);
                self.run(Command::SignIn {
                    server: self.server.trim().to_owned(),
                    email: self.email.trim().to_owned(),
                    password,
                    remember: self.remember_session,
                });
            }
            if let Some(error) = &self.error {
                ui.text(error);
            }
            self.update_controls(ui);
        });
    }

    fn chat(&mut self, ui: &mut Ui<'_>) {
        let mut navigation = self.room;
        let mut save = None;
        let compact = ui.available_width() < 740.0;
        ui.row().fill().children(|ui| {
            if !compact || self.show_rooms {
                ui.column().w(if compact { 160 } else { 228 }).h_fill().p(12).gap(8).bg_muted().children(|ui| {
                    ui.row().gap(8).items_center().p(8).children(|ui| {
                        brand_mark(ui);
                        ui.heading("Campfire");
                    });
                    ui.separator();
                    ui.scroll().fill().gap(2).children(|ui| {
                        for (title, direct) in [("Channels", false), ("Direct messages", true)] {
                            let mut rooms = self.rooms.iter().filter(|room| (room.kind == "direct") == direct).peekable();
                            if rooms.peek().is_none() {
                                continue;
                            }
                            ui.sidebar_label(title);
                            for room in rooms {
                                ui.sidebar_item(&mut navigation, Some(room.id), &room.name).icon(room_icon(room)).disabled(self.busy);
                                if !direct && self.room == Some(room.id) {
                                    for member in &self.members {
                                        ui.row().w_fill().pl(28).pr(8).py(3).gap(10).items_center().children(|ui| {
                                            person_avatar(ui, member, &self.avatars, 20.0);
                                            ui.text(&member.name).muted().truncate();
                                        });
                                    }
                                }
                            }
                        }
                    });
                    ui.separator();
                    ui.row().w_fill().px(8).gap(8).items_center().children(|ui| {
                        let size = ui.theme().font_size + 2.0;
                        if let Some(person) = &self.account {
                            person_avatar(ui, person, &self.avatars, size);
                        } else {
                            ui.avatar(&self.account_email).size(size);
                        }
                        ui.text(&self.account_email).truncate();
                    });
                    ui.separator();
                    let mut sign_out = false;
                    if ui.sidebar_item(&mut sign_out, true, "Sign out").icon(IconName::LogOut).disabled(self.busy).changed() {
                        self.call = None;
                        self.run(Command::SignOut);
                    }
                    self.update_controls(ui);
                });
            }
            ui.column().fill().p(16).gap(10).children(|ui| {
                if compact
                    && ui.button(if self.show_rooms { "Hide rooms" } else { "Show rooms" }).icon(IconName::Hash).ghost().small().clicked()
                {
                    self.show_rooms = !self.show_rooms;
                }
                if let Some(error) = &self.error {
                    ui.text(error);
                }
                if let Some(error) = &self.room_error {
                    ui.text(error);
                }
                let Some(room) = self.room else {
                    ui.text("No rooms available");
                    return;
                };
                if let Some(info) = self.rooms.iter().find(|item| item.id == room) {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.icon(room_icon(info));
                        ui.heading(&info.name).truncate();
                        ui.spacer();
                        theme_button(ui);
                    });
                }
                let locked = self.busy;
                self.voice_controls(ui, room, locked);
                ui.separator();
                if self.pending_latest.is_some()
                    && ui.button("Jump to latest").icon(IconName::ArrowDown).disabled(locked || self.refreshing).clicked()
                    && let Some(page) = self.pending_latest.take()
                {
                    self.older.clear();
                    self.apply_page(page, false);
                }
                let mut load_older = false;
                if let Some(started) = self.room_loading_since {
                    if started.elapsed() >= LOADER_DELAY {
                        self.spinner_since.get_or_insert_with(Instant::now);
                        ui.row().w_fill().justify_center().items_center().gap(8).p(8).children(|ui| {
                            ui.spinner();
                            ui.text("Loading messages…").muted();
                        });
                    } else {
                        ui.request_repaint_after(LOADER_DELAY.saturating_sub(started.elapsed()));
                    }
                }
                ui.scroll().fill().gap(8).stick_to_end().children(|ui| {
                    if self.before.is_some()
                        && ui.button("Load older messages").icon(IconName::ChevronUp).disabled(locked || self.refreshing).clicked()
                    {
                        load_older = true;
                    }
                    for message in self.older.iter().chain(&self.latest) {
                        ui.row().w_fill().p(4).gap(10).children(|ui| {
                            person_avatar(ui, &message.creator, &self.avatars, 28.0);
                            ui.column().w_fill().gap(4).children(|ui| {
                                ui.row().gap(6).items_center().children(|ui| {
                                    ui.text(&message.creator.name).font_bold();
                                    if message.edited {
                                        ui.text("edited").muted().text_sm();
                                    }
                                });
                                if !message.body.plain_text.is_empty() {
                                    ui.text(&message.body.plain_text);
                                }
                                if let Some(file) = &message.attachment {
                                    if file.has_image_preview()
                                        && let Some(bitmap) = self.avatars.get(&file.url).and_then(Option::as_ref)
                                    {
                                        attachment_preview(ui, file, bitmap);
                                    }
                                    if ui.button(&file.filename).icon(IconName::Download).outline().disabled(locked).clicked() {
                                        save = Some(file.clone());
                                    }
                                }
                            });
                        });
                    }
                });
                if load_older {
                    self.run(Command::Messages { room, before: self.before });
                }
                let draft = ui.text_input(&mut self.draft).placeholder("Message");
                let enter = (if self.busy { draft.read_only() } else { draft }).submitted();
                if enter && !self.busy {
                    self.submit(room);
                }
                ui.row().gap(8).children(|ui| {
                    if ui.button("Attach file").icon(IconName::Paperclip).disabled(locked).clicked() {
                        ui.show_file_dialog(self.upload_dialog_key(), FileDialog::open_file());
                    }
                    if self.file.is_some() && ui.button("Remove attachment").icon(IconName::Trash).disabled(locked).clicked() {
                        self.file = None;
                    }
                    if ui
                        .button("Send")
                        .icon(IconName::Send)
                        .primary()
                        .disabled(locked || (self.draft.trim().is_empty() && self.file.is_none()))
                        .clicked()
                    {
                        self.submit(room);
                    }
                });
                if let Some(file) = &self.file {
                    ui.text(file.file_name().unwrap_or_default().to_string_lossy());
                }
            });
        });
        if navigation != self.room && self.signed_in && !self.busy {
            self.open_room(navigation);
        }
        if let Some(attachment) = save {
            let filename = attachment.filename.rsplit(['/', '\\']).next().unwrap_or("attachment");
            ui.show_file_dialog("download", FileDialog::save_file().file_name(filename));
            self.download = Some(attachment);
        }
        if let Some([path]) = ui.file_dialog_result(self.upload_dialog_key()) {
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
    fn check_updates(&mut self) {
        self.desktop_updates.notice = None;
        self.desktop_updates.busy = self.enqueue(Command::CheckUpdates);
    }

    fn update_controls(&mut self, ui: &mut Ui<'_>) {
        if let Some(package) = &self.desktop_updates.available
            && ui
                .button(format!("Download {}", package.version))
                .icon(IconName::Download)
                .w_fill()
                .ghost()
                .small()
                .disabled(self.desktop_updates.busy)
                .clicked()
        {
            ui.show_file_dialog("desktop-update", FileDialog::save_file().file_name(&package.name));
        }
        let mut check = false;
        if ui.sidebar_item(&mut check, true, "Check for updates").icon(IconName::Refresh).disabled(self.desktop_updates.busy).changed() {
            self.check_updates();
        }
        if let Some(notice) = &self.desktop_updates.notice {
            ui.text(notice).muted().text_sm();
        }
    }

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
                    .icon(if call.muted() { IconName::Mic } else { IconName::MicOff })
                    .disabled(call.leaving() || !matches!(status, voice::CallStatus::Connected))
                    .clicked()
                {
                    call.toggle_mute();
                }
                if ui.button("Leave call").icon(IconName::LogOut).disabled(call.leaving()).clicked() {
                    call.leave();
                }
            } else if ui.button("Join voice muted").icon(IconName::Headphones).disabled(locked).clicked() {
                self.run(Command::JoinVoice(room));
            }
        });
    }
}

impl Desktop {
    fn persist_login_fields(&mut self) -> bool {
        self.save_login_at = None;
        if !self.login_fields_dirty {
            return true;
        }
        let mut saved = preferences::Preferences::load();
        let old_server = saved.server.clone();
        let old_email = saved.email.clone();
        if self.server.trim().is_empty() {
            saved.server.clear();
        } else if let Ok(origin) = api::server_origin(&self.server) {
            saved.server = origin;
        }
        saved.email = self.email.trim().to_owned();
        if saved.server != old_server || saved.email != old_email {
            saved.remember_session = false;
        }
        match saved.save() {
            Ok(()) => {
                self.login_fields_dirty = false;
                self.close_after_save_error = false;
                true
            }
            Err(error) => {
                self.error = Some(format!("Could not save your sign-in settings: {error}"));
                false
            }
        }
    }
}

impl App for Desktop {
    fn close_requested(&mut self, _window: cpui::Window) -> bool {
        if self.persist_login_fields() || self.close_after_save_error {
            return true;
        }
        self.close_after_save_error = true;
        if let Some(error) = &mut self.error {
            error.push_str(". Close again to quit without saving.");
        }
        self.notifications.wake();
        false
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.notifications.waker.get_or_init(|| ui.waker());
        self.receive();
        if std::mem::take(&mut self.restore_pending) && !self.server.is_empty() && !self.email.is_empty() {
            self.run(Command::RestoreSession { server: self.server.clone(), email: self.email.clone() });
        }
        if let Some(deadline) = self.save_login_at {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.persist_login_fields();
            } else {
                ui.request_repaint_after(remaining);
            }
        }
        if self.delayed_page.is_some() {
            let remaining = self.spinner_since.map_or(Duration::ZERO, |shown| LOADER_MINIMUM.saturating_sub(shown.elapsed()));
            if remaining.is_zero() {
                if let Some(page) = self.delayed_page.take() {
                    self.finish_room_page(page);
                }
            } else {
                ui.request_repaint_after(remaining);
            }
        }
        if self.signed_in {
            self.queue_avatars();
        }
        if let Some([target]) = ui.file_dialog_result("desktop-update")
            && let Some(package) = &self.desktop_updates.available
        {
            self.desktop_updates.busy = self.enqueue(Command::DownloadUpdate { package: package.clone(), target: target.clone() });
        }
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
            if !self.busy
                && !self.refreshing
                && !self.selecting_room
                && (self.notifications.take_invalidation() || self.next_poll <= Instant::now())
            {
                self.next_poll = Instant::now() + Duration::from_secs(30);
                self.refreshing = self.enqueue(Command::Refresh { room: self.room, revision: self.revision });
            }
        } else {
            self.sign_in(ui);
        }
        if self.signed_in && !self.busy && !self.refreshing && !self.selecting_room {
            ui.request_repaint_after(self.next_poll.saturating_duration_since(Instant::now()));
        }
    }
}

fn attachment_preview(ui: &mut Ui<'_>, file: &Attachment, bitmap: &Bitmap) {
    let width = ui.available_width().clamp(64.0, 224.0);
    ui.row().w(width).h(144).items_center().justify_center().rounded_md().bg_muted().children(|ui| {
        let (w, h) = bitmap.size();
        let scale = (width / w as f32).min(144.0 / h as f32);
        ui.image(bitmap).size(w as f32 * scale, h as f32 * scale).alt(&file.filename);
    });
}

fn person_avatar(ui: &mut Ui<'_>, person: &Creator, avatars: &std::collections::HashMap<String, Option<Bitmap>>, size: f32) {
    let avatar = ui.avatar(&person.name).size(size);
    if let Some(bitmap) = person.avatar_url.as_ref().and_then(|url| avatars.get(url)).and_then(Option::as_ref) {
        avatar.image(bitmap);
    }
}

fn theme_button(ui: &mut Ui<'_>) {
    let dark = ui.theme().is_dark();
    let (label, icon) = if dark { ("Light theme", IconName::Sun) } else { ("Dark theme", IconName::Moon) };
    if ui.button(label).icon(icon).ghost().small().clicked() {
        ui.set_appearance(if dark { Appearance::Light } else { Appearance::Dark });
        let mut saved = preferences::Preferences::load();
        saved.dark = Some(!dark);
        let _ = saved.save();
    }
}

fn brand_mark(ui: &mut Ui<'_>) {
    static LIGHT: std::sync::OnceLock<Bitmap> = std::sync::OnceLock::new();
    static DARK: std::sync::OnceLock<Bitmap> = std::sync::OnceLock::new();
    let (cache, bytes): (_, &[u8]) = if ui.theme().is_dark() {
        (&DARK, include_bytes!("../assets/brand-dark.png"))
    } else {
        (&LIGHT, include_bytes!("../assets/brand-light.png"))
    };
    let image = cache.get_or_init(|| Bitmap::from_png(bytes).expect("valid Campfire brand artwork"));
    ui.image(image).w(29).h(29);
}

fn room_icon(room: &Room) -> IconName {
    match room.kind.as_str() {
        "direct" => IconName::MessageSquare,
        "closed" => IconName::Lock,
        _ => IconName::Hash,
    }
}

fn main() -> Result<(), cpui::Error> {
    // match the light and dark [--primary] colors in [web/src/style.css]
    let light = Theme::light().with_accent(Color::hex(0x176b61));
    let mut dark = Theme::dark().with_accent(Color::hex(0x82c9bf));
    dark.accent_foreground = Color::hex(0x102a27);
    let appearance = match preferences::Preferences::load().dark {
        Some(true) => Appearance::Dark,
        Some(false) => Appearance::Light,
        None => Appearance::System,
    };
    cpui::run(Options::new("Campfire").size(1024, 720).min_size(560, 420).themes(light, dark).appearance(appearance), Desktop::new())
}

#[cfg(test)]
mod room_tests {
    use super::*;
    use std::sync::mpsc;

    fn desktop() -> (Desktop, mpsc::Receiver<Command>, Sender<Update>) {
        let mut desktop = Desktop::new();
        let (commands, inbox) = mpsc::channel();
        let (outbox, updates) = mpsc::channel();
        desktop.commands = commands;
        desktop.updates = updates;
        desktop.signed_in = true;
        (desktop, inbox, outbox)
    }

    #[test]
    fn removed_rooms_lose_cached_history_and_drafts_including_the_active_room() {
        let (mut desktop, _inbox, _) = desktop();
        for id in 1..=3 {
            desktop.open_room(Some(id));
            desktop.room_loading_since = None;
            desktop.draft = format!("draft {id}");
        }
        let room = |id| Room { id, name: format!("room {id}"), kind: "closed".into(), involvement: None };
        desktop.update_rooms(Rooms { rooms: vec![room(2)], last_room_id: None });
        assert_eq!(desktop.room, Some(2));
        assert_eq!(desktop.draft, "draft 2");
        assert!(desktop.drafts.is_empty());
        assert!(desktop.room_cache.is_empty());
    }

    #[test]
    fn expired_session_during_send_closes_the_room_immediately() {
        let (mut desktop, inbox, updates) = desktop();
        desktop.open_room(Some(1));
        desktop.draft = "test".into();
        desktop.submit(1);
        updates.send(Update::Sent { room: 1, result: Err(api::UNAUTHORIZED.into()) }).unwrap();
        desktop.receive();
        assert!(!desktop.signed_in);
        assert!(desktop.room.is_none());
        assert!(desktop.drafts.is_empty());
        assert!(matches!(inbox.try_iter().last(), Some(Command::SignOut)));
    }

    #[test]
    fn upload_dialog_result_only_matches_the_original_room_and_session() {
        let (mut desktop, _inbox, _) = desktop();
        desktop.open_room(Some(1));
        let opened = desktop.upload_dialog_key();
        desktop.open_room(Some(2));
        assert_ne!(desktop.upload_dialog_key(), opened);
        desktop.open_room(Some(1));
        assert_eq!(desktop.upload_dialog_key(), opened);
        desktop.generation += 1;
        assert_ne!(desktop.upload_dialog_key(), opened);
    }

    #[test]
    fn switching_away_and_back_rejects_the_first_selection() {
        let (mut desktop, inbox, updates) = desktop();
        desktop.refreshing = true;
        desktop.open_room(Some(1));
        let first = desktop.revision;
        desktop.open_room(Some(2));
        desktop.open_room(Some(1));
        let current = desktop.revision;
        assert!(matches!(inbox.try_iter().last(), Some(Command::SelectRoom { room: Some(1), revision }) if revision == current));
        for (revision, before) in [(current, Some(10)), (first, Some(5))] {
            updates.send(Update::RoomPage { room: 1, revision, result: Ok(Messages { messages: vec![], before }) }).unwrap();
        }
        desktop.receive();
        assert_eq!(desktop.before, Some(10));
        assert!(desktop.refreshing);
        assert!(desktop.selecting_room);
    }

    #[test]
    fn foreground_action_discards_delayed_page_and_retry_clears_room_error() {
        let (mut desktop, _inbox, updates) = desktop();
        desktop.open_room(Some(1));
        desktop.spinner_since = Some(Instant::now());
        desktop.delayed_page = Some(Messages { messages: vec![], before: Some(5) });
        desktop.run(Command::JoinVoice(1));
        assert!(desktop.delayed_page.is_none());
        assert!(!desktop.selecting_room);
        let revision = desktop.revision;
        updates.send(Update::RoomPage { room: 1, revision, result: Err("initial load failed".into()) }).unwrap();
        desktop.receive();
        assert_eq!(desktop.room_error.as_deref(), Some("initial load failed"));
        desktop.error = Some("unrelated error".into());
        updates.send(Update::RoomPage { room: 1, revision, result: Ok(Messages { messages: vec![], before: None }) }).unwrap();
        desktop.receive();
        assert!(desktop.room_error.is_none());
        desktop.open_room(Some(2));
        desktop.room_error = Some("another initial load failed".into());
        desktop.open_room(Some(3));
        assert!(desktop.room_error.is_none());
        assert_eq!(desktop.error.as_deref(), Some("unrelated error"));
    }
}
