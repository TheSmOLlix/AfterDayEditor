//! Rooms on the internet through Epic Online Services.
//!
//! Players see nothing of the service: it knows them only by an anonymous id of their device, its
//! overlay is switched off, and a room is entered with a short code that the game shows itself.

mod sdk;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::transport::{
    new_room_code, Delivery, Failure, PeerId, Transport, TransportEvent, HOST,
};
use sdk::*;

const LIBRARY: &str = "EOSSDK-Win64-Shipping.dll";
/// How long signing in and entering a room may take together.
const PATIENCE: Duration = Duration::from_secs(25);
/// Every service has this many ticket numbers. Its first one is for everything that does not
/// belong to one room.
const TICKETS: usize = 1 << 16;

/// The game's ids at the service, from its developer portal. They ship with the game, so the
/// client they name must have no more rights than a player.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct OnlineKeys {
    pub product_id: String,
    pub sandbox_id: String,
    pub deployment_id: String,
    pub client_id: String,
    pub client_secret: String,
}

impl OnlineKeys {
    pub const FILE: &'static str = "online.json";

    /// `None` when the project has no such file or nobody has filled it in.
    pub fn of_project(root: &Path) -> Result<Option<Self>, String> {
        let text = match ad_core::files::read_to_string(&root.join(Self::FILE)) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", Self::FILE)),
        };
        let keys: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("{}: {e}", Self::FILE))?;
        let missing = keys.missing();
        match missing.len() {
            0 => Ok(Some(keys)),
            5 => Ok(None),
            _ => Err(format!("{}: {} is empty", Self::FILE, missing.join(", "))),
        }
    }

    fn missing(&self) -> Vec<&'static str> {
        [
            ("product_id", &self.product_id),
            ("sandbox_id", &self.sandbox_id),
            ("deployment_id", &self.deployment_id),
            ("client_id", &self.client_id),
            ("client_secret", &self.client_secret),
        ]
        .into_iter()
        .filter(|(_, value)| value.trim().is_empty())
        .map(|(name, _)| name)
        .collect()
    }
}

/// Looks for the service's library: beside the program, in the project, in Unreal Engine.
pub fn find_library(project: &Path) -> Option<PathBuf> {
    let program = std::env::current_exe().ok();
    let beside_program = program.as_deref().and_then(Path::parent);
    let near = [beside_program, Some(project)]
        .into_iter()
        .flatten()
        .map(|folder| folder.join(LIBRARY));
    let mut engines: Vec<PathBuf> = std::env::var_os("ProgramFiles")
        .and_then(|files| std::fs::read_dir(Path::new(&files).join("Epic Games")).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("Engine/Binaries/Win64").join(LIBRARY))
        .collect();
    engines.sort();
    let found = near
        .chain(engines.into_iter().rev())
        .find(|path| path.is_file());
    found
}

/// This program's connection to the service. It outlives the rooms opened with it.
pub struct Online(Rc<Service>);

impl Online {
    pub fn start(keys: &OnlineKeys, library: &Path, game: &str) -> Result<Self, String> {
        Service::start(load(library, game)?, keys).map(|service| Self(Rc::new(service)))
    }

    /// Keeps the connection working. Call it every frame while no room is open.
    pub fn tick(&self) {
        self.0.tick();
    }

    /// Opens a room for `seats` players, the host included.
    pub fn host(&self, seats: u32) -> EosTransport {
        EosTransport::new(&self.0, true, new_room_code(), seats)
    }

    pub fn join(&self, code: &str) -> EosTransport {
        EosTransport::new(&self.0, false, code.to_string(), 0)
    }
}

static SDK: OnceLock<Sdk> = OnceLock::new();

fn load(library: &Path, game: &str) -> Result<&'static Sdk, String> {
    if let Some(sdk) = SDK.get() {
        return Ok(sdk);
    }
    let sdk = Sdk::load(library).map_err(|e| format!("{}: {e}", library.display()))?;
    let name: String = game.chars().filter(|c| (' '..='~').contains(c)).take(64).collect();
    let name = c_text(if name.trim().is_empty() { "Game" } else { &name })?;
    let version = c_text(env!("CARGO_PKG_VERSION"))?;
    let options = InitializeOptions {
        api_version: 5,
        allocate: null(),
        reallocate: null(),
        release: null(),
        product_name: name.as_ptr(),
        product_version: version.as_ptr(),
        reserved: null(),
        system_options: null(),
        thread_affinity: null(),
    };
    // SAFETY: the options and their texts live until the call returns.
    let code = unsafe { (sdk.EOS_Initialize)(&options) };
    if code != Code::SUCCESS && code != Code::ALREADY_CONFIGURED {
        return Err(sdk.describe(code));
    }
    // SAFETY: the SDK is initialized and the callback is a static function.
    unsafe {
        (sdk.EOS_Logging_SetCallback)(on_log);
        (sdk.EOS_Logging_SetLogLevel)(ALL_LOG_CATEGORIES, LOG_WARNING);
    }
    Ok(SDK.get_or_init(|| sdk))
}

/// Ends the service's threads. Call it once, as the last thing before the program ends.
pub fn shut_down() {
    if let Some(sdk) = SDK.get() {
        // SAFETY: nothing calls the SDK afterwards.
        unsafe { (sdk.EOS_Shutdown)() };
    }
}

fn c_text(text: &str) -> Result<CString, String> {
    CString::new(text.trim()).map_err(|_| "a zero byte in a text".to_string())
}

// ---------------------------------------------------------------- answers of the service

/// Answers come through C functions while the service ticks and wait here for their owner.
enum News {
    DeviceReady(Code),
    SignedIn {
        result: Code,
        user: UserId,
        continuance: Handle,
    },
    UserCreated {
        result: Code,
        user: UserId,
    },
    SignInExpires,
    RoomOpened {
        result: Code,
        room: String,
    },
    RoomFound(Code),
    RoomEntered {
        result: Code,
        room: String,
    },
    RoomLeft,
    MemberGone {
        room: String,
        user: UserId,
    },
    ConnectionWanted(UserId),
    ConnectionLost {
        user: UserId,
        reason: i32,
    },
}

// SAFETY: the handles inside are only used again by the thread that ticks the service.
unsafe impl Send for News {}

static NEWS: Mutex<Vec<(usize, News)>> = Mutex::new(Vec::new());
static SERVICES: AtomicUsize = AtomicUsize::new(0);

/// The `client_data` of every request is a ticket number, not a pointer.
fn post(ticket: Handle, news: News) {
    if let Ok(mut waiting) = NEWS.lock() {
        waiting.push((ticket as usize, news));
    }
}

fn ticket(number: usize) -> Handle {
    number as Handle
}

// SAFETY of all callbacks: the SDK passes a valid structure that lives during the call.

extern "system" fn on_log(message: *const LogMessage) {
    let (category, text, level) = unsafe {
        let message = &*message;
        (
            read_text(message.category),
            read_text(message.message),
            message.level,
        )
    };
    let level = if text.contains("credentials already exist") {
        // Every start but the first on a computer. We asked just to be sure.
        log::Level::Debug
    } else if level < LOG_WARNING {
        log::Level::Error
    } else {
        log::Level::Warn
    };
    log::log!(level, "online service, {category}: {text}");
}

extern "system" fn on_device_ready(info: *const DoneInfo) {
    let info = unsafe { &*info };
    post(info.client_data, News::DeviceReady(info.result));
}

extern "system" fn on_signed_in(info: *const LoginInfo) {
    let info = unsafe { &*info };
    post(
        info.client_data,
        News::SignedIn {
            result: info.result,
            user: info.user,
            continuance: info.continuance,
        },
    );
}

extern "system" fn on_user_created(info: *const CreateUserInfo) {
    let info = unsafe { &*info };
    post(
        info.client_data,
        News::UserCreated {
            result: info.result,
            user: info.user,
        },
    );
}

extern "system" fn on_sign_in_expires(info: *const AuthExpirationInfo) {
    post(unsafe { &*info }.client_data, News::SignInExpires);
}

extern "system" fn on_room_opened(info: *const LobbyInfo) {
    let info = unsafe { &*info };
    let room = unsafe { read_text(info.lobby_id) };
    let result = info.result;
    post(info.client_data, News::RoomOpened { result, room });
}

extern "system" fn on_room_found(info: *const DoneInfo) {
    let info = unsafe { &*info };
    post(info.client_data, News::RoomFound(info.result));
}

extern "system" fn on_room_entered(info: *const LobbyInfo) {
    let info = unsafe { &*info };
    let room = unsafe { read_text(info.lobby_id) };
    let result = info.result;
    post(info.client_data, News::RoomEntered { result, room });
}

extern "system" fn on_room_left(info: *const LobbyInfo) {
    post(unsafe { &*info }.client_data, News::RoomLeft);
}

extern "system" fn on_member_status(info: *const MemberStatusInfo) {
    let info = unsafe { &*info };
    if info.status != MEMBER_JOINED && info.status != MEMBER_PROMOTED {
        let room = unsafe { read_text(info.lobby_id) };
        let user = info.user;
        post(info.client_data, News::MemberGone { room, user });
    }
}

extern "system" fn on_connection_wanted(info: *const ConnectionRequestInfo) {
    let info = unsafe { &*info };
    post(info.client_data, News::ConnectionWanted(info.remote));
}

extern "system" fn on_connection_lost(info: *const ConnectionClosedInfo) {
    let info = unsafe { &*info };
    post(
        info.client_data,
        News::ConnectionLost {
            user: info.remote,
            reason: info.reason,
        },
    );
}

// ---------------------------------------------------------------- signing in

enum Account {
    SignedOut,
    SigningIn,
    SignedIn(UserId),
    Failed(String),
}

struct Service {
    sdk: &'static Sdk,
    platform: Handle,
    connect: Handle,
    lobby: Handle,
    p2p: Handle,
    /// Start of every room's name, so that rooms of different games cannot be mixed up.
    prefix: String,
    account: RefCell<Account>,
    /// Our first ticket.
    ticket: usize,
    last_ticket: Cell<usize>,
    /// News for the open rooms, by ticket.
    mail: RefCell<HashMap<usize, Vec<News>>>,
    /// Rooms we have asked to leave and got no answer about yet.
    leaving: Cell<usize>,
}

impl Service {
    fn start(sdk: &'static Sdk, keys: &OnlineKeys) -> Result<Self, String> {
        let product_id = c_text(&keys.product_id)?;
        let sandbox_id = c_text(&keys.sandbox_id)?;
        let deployment_id = c_text(&keys.deployment_id)?;
        let client_id = c_text(&keys.client_id)?;
        let client_secret = c_text(&keys.client_secret)?;
        let options = PlatformOptions {
            api_version: 15,
            reserved: null(),
            product_id: product_id.as_ptr(),
            sandbox_id: sandbox_id.as_ptr(),
            client_id: client_id.as_ptr(),
            client_secret: client_secret.as_ptr(),
            is_server: 0,
            encryption_key: null(),
            country: null(),
            locale: null(),
            deployment_id: deployment_id.as_ptr(),
            flags: DISABLE_OVERLAYS,
            cache_directory: null(),
            tick_budget_ms: 0,
            rtc_options: null(),
            integrated_platforms: null_mut(),
            system_options: null(),
            network_timeout: null(),
        };
        // SAFETY: the options and their texts live until the call returns.
        let platform = unsafe { (sdk.EOS_Platform_Create)(&options) };
        if platform.is_null() {
            return Err("the service does not accept the keys in online.json".into());
        }
        // SAFETY: the platform was just created.
        let (connect, lobby, p2p) = unsafe {
            (
                (sdk.EOS_Platform_GetConnectInterface)(platform),
                (sdk.EOS_Platform_GetLobbyInterface)(platform),
                (sdk.EOS_Platform_GetP2PInterface)(platform),
            )
        };
        let first_ticket = TICKETS * SERVICES.fetch_add(1, Ordering::Relaxed);
        let options = NoOptions { api_version: 1 };
        // SAFETY: as above; the callback is a static function.
        unsafe {
            (sdk.EOS_Connect_AddNotifyAuthExpiration)(
                connect,
                &options,
                ticket(first_ticket),
                on_sign_in_expires,
            )
        };
        let id: Vec<char> = keys
            .deployment_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        Ok(Self {
            sdk,
            platform,
            connect,
            lobby,
            p2p,
            prefix: id[id.len().saturating_sub(8)..].iter().collect(),
            account: RefCell::new(Account::SignedOut),
            ticket: first_ticket,
            last_ticket: Cell::new(first_ticket),
            mail: RefCell::default(),
            leaving: Cell::new(0),
        })
    }

    fn tick(&self) {
        // SAFETY: the platform lives as long as `self`.
        unsafe { (self.sdk.EOS_Platform_Tick)(self.platform) };
        let ours = |ticket: usize| ticket / TICKETS == self.ticket / TICKETS;
        let news: Vec<(usize, News)> = match NEWS.lock() {
            Ok(mut waiting) => {
                let (news, others) = waiting.drain(..).partition(|(ticket, _)| ours(*ticket));
                *waiting = others;
                news
            }
            Err(_) => return,
        };
        for (ticket, news) in news {
            if ticket == self.ticket {
                self.hear(news);
                continue;
            }
            if let Some(mail) = self.mail.borrow_mut().get_mut(&ticket) {
                mail.push(news);
                continue;
            }
            // Nobody waits for this room any more.
            match news {
                News::RoomOpened { result, room } if result == Code::SUCCESS => {
                    self.leave(&room, true);
                }
                News::RoomEntered { result, room } if result == Code::SUCCESS => {
                    self.leave(&room, false);
                }
                _ => {}
            }
        }
    }

    fn sign_in(&self) {
        log::info!("Signing in to the online service");
        self.account.replace(Account::SigningIn);
        let options = CreateDeviceIdOptions {
            api_version: 1,
            device_model: c"PC Windows".as_ptr(),
        };
        // SAFETY: valid interface, options and callback.
        unsafe {
            (self.sdk.EOS_Connect_CreateDeviceId)(
                self.connect,
                &options,
                ticket(self.ticket),
                on_device_ready,
            )
        };
    }

    fn log_in(&self) {
        let credentials = Credentials {
            api_version: 1,
            token: null(),
            kind: DEVICE_ID_TOKEN,
        };
        // The service demands a name. The real one goes only to the other players.
        let user = UserLoginInfo {
            api_version: 2,
            display_name: c"Player".as_ptr(),
            nsa_id_token: null(),
        };
        let options = LoginOptions {
            api_version: 2,
            credentials: &credentials,
            user: &user,
        };
        // SAFETY: valid interface, options and callback.
        unsafe {
            (self.sdk.EOS_Connect_Login)(self.connect, &options, ticket(self.ticket), on_signed_in)
        };
    }

    fn hear(&self, news: News) {
        match news {
            News::DeviceReady(Code::SUCCESS | Code::DUPLICATE_NOT_ALLOWED)
            | News::SignInExpires => self.log_in(),
            News::DeviceReady(code) => self.sign_in_failed(code),
            News::SignedIn {
                result: Code::INVALID_USER,
                continuance,
                ..
            } if !continuance.is_null() => {
                let options = CreateUserOptions {
                    api_version: 1,
                    continuance,
                };
                // SAFETY: valid interface, options and callback.
                unsafe {
                    (self.sdk.EOS_Connect_CreateUser)(
                        self.connect,
                        &options,
                        ticket(self.ticket),
                        on_user_created,
                    )
                };
            }
            News::SignedIn { result, user, .. } | News::UserCreated { result, user } => {
                if result == Code::SUCCESS {
                    log::info!("Signed in");
                    self.account.replace(Account::SignedIn(user));
                } else {
                    self.sign_in_failed(result);
                }
            }
            News::RoomLeft => self.leaving.set(self.leaving.get().saturating_sub(1)),
            _ => {}
        }
    }

    fn sign_in_failed(&self, code: Code) {
        // SAFETY: a pure function.
        if unsafe { (self.sdk.EOS_EResult_IsOperationComplete)(code) } == 0 {
            return;
        }
        let reason = format!("signing in: {}", self.sdk.describe(code));
        log::warn!("online service, {reason}");
        self.account.replace(Account::Failed(reason));
    }

    /// The signed-in user, or why there is none. `None` while the answer is on its way.
    fn user(&self) -> Option<Result<UserId, String>> {
        match &*self.account.borrow() {
            Account::SignedIn(user) => Some(Ok(*user)),
            Account::Failed(reason) => Some(Err(reason.clone())),
            Account::SignedOut | Account::SigningIn => None,
        }
    }

    fn leave(&self, room: &str, is_host: bool) {
        let (Some(Ok(user)), Ok(lobby_id)) = (self.user(), c_text(room)) else {
            return;
        };
        let options = UserLobbyOptions {
            api_version: 1,
            user,
            lobby_id: lobby_id.as_ptr(),
        };
        let leave = if is_host {
            self.sdk.EOS_Lobby_DestroyLobby
        } else {
            self.sdk.EOS_Lobby_LeaveLobby
        };
        log::info!("Leaving the room, LobbyId {room}");
        self.leaving.set(self.leaving.get() + 1);
        // SAFETY: valid interface, options and callback.
        unsafe { leave(self.lobby, &options, ticket(self.ticket), on_room_left) };
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // The others should hear that we left before the line goes dead.
        let started = Instant::now();
        while self.leaving.get() > 0 && started.elapsed() < Duration::from_secs(1) {
            self.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: nobody else has this platform.
        unsafe { (self.sdk.EOS_Platform_Release)(self.platform) };
    }
}

// ---------------------------------------------------------------- one room

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    SigningIn,
    Opening,
    Searching,
    Entering,
    Open,
    Over,
}

pub struct EosTransport {
    service: Rc<Service>,
    ticket: usize,
    is_host: bool,
    code: String,
    seats: u32,
    stage: Stage,
    started: Instant,
    me: UserId,
    peers: HashMap<PeerId, UserId>,
    next_peer: PeerId,
    search: Handle,
    /// The room found by the search, and whose it is.
    found: Handle,
    owner: UserId,
    /// True from entering the room until leaving it.
    inside: bool,
    members: NotificationId,
    requests: NotificationId,
    closings: NotificationId,
}

impl EosTransport {
    fn new(service: &Rc<Service>, is_host: bool, code: String, seats: u32) -> Self {
        let ticket = service.last_ticket.get() + 1;
        service.last_ticket.set(ticket);
        service.mail.borrow_mut().insert(ticket, Vec::new());
        if !matches!(
            &*service.account.borrow(),
            Account::SignedIn(_) | Account::SigningIn
        ) {
            service.sign_in();
        }
        Self {
            service: service.clone(),
            ticket,
            is_host,
            code,
            seats,
            stage: Stage::SigningIn,
            started: Instant::now(),
            me: UserId(null_mut()),
            peers: HashMap::new(),
            next_peer: HOST + 1,
            search: null_mut(),
            found: null_mut(),
            owner: UserId(null_mut()),
            inside: false,
            members: 0,
            requests: 0,
            closings: 0,
        }
    }

    fn room(&self) -> String {
        format!("{}{}", self.service.prefix, self.code)
    }

    /// Only computers that know the room's code can use the socket named after it.
    fn socket(&self) -> SocketId {
        SocketId::new(&self.room())
    }

    fn fail(&mut self, failure: Failure, events: &mut Vec<TransportEvent>) {
        if self.stage != Stage::Over {
            self.stage = Stage::Over;
            events.push(TransportEvent::Failed(failure));
        }
    }

    fn unreachable(&self, doing: &str, code: Code) -> Failure {
        Failure::Unreachable(format!("{doing}: {}", self.service.sdk.describe(code)))
    }

    fn open_room(&mut self) -> Result<(), Failure> {
        self.stage = Stage::Opening;
        let lobby_id = c_text(&self.room()).map_err(Failure::Unreachable)?;
        log::info!("Opening a room for {}, LobbyId {}", self.seats, self.room());
        let options = CreateLobbyOptions {
            api_version: 10,
            user: self.me,
            max_members: self.seats,
            permission: PUBLIC_ADVERTISED,
            presence: 0,
            allow_invites: 0,
            bucket: c"rooms".as_ptr(),
            disable_host_migration: 1,
            enable_rtc_room: 0,
            rtc_options: null(),
            lobby_id: lobby_id.as_ptr(),
            enable_join_by_id: 0,
            rejoin_needs_invite: 0,
            platforms: null(),
            platform_count: 0,
            crossplay_opt_out: 0,
            rtc_join_action: 0,
        };
        // SAFETY: valid interface, options and callback.
        unsafe {
            (self.service.sdk.EOS_Lobby_CreateLobby)(
                self.service.lobby,
                &options,
                ticket(self.ticket),
                on_room_opened,
            )
        };
        Ok(())
    }

    fn look_for_room(&mut self) -> Result<(), Failure> {
        self.stage = Stage::Searching;
        let sdk = self.service.sdk;
        let lobby_id = c_text(&self.room()).map_err(Failure::Unreachable)?;
        log::info!("Looking for the room {}, LobbyId {}", self.code, self.room());
        let size = NumberOptions {
            api_version: 1,
            number: 1,
        };
        let wanted = SetLobbyIdOptions {
            api_version: 1,
            lobby_id: lobby_id.as_ptr(),
        };
        let find = FindOptions {
            api_version: 1,
            user: self.me,
        };
        // SAFETY: valid interface, options and callback; the search is only used if created.
        let code = unsafe {
            let created =
                (sdk.EOS_Lobby_CreateLobbySearch)(self.service.lobby, &size, &mut self.search);
            if created == Code::SUCCESS {
                (sdk.EOS_LobbySearch_SetLobbyId)(self.search, &wanted)
            } else {
                created
            }
        };
        if code != Code::SUCCESS {
            return Err(self.unreachable("searching", code));
        }
        // SAFETY: as above.
        unsafe {
            (sdk.EOS_LobbySearch_Find)(self.search, &find, ticket(self.ticket), on_room_found)
        };
        Ok(())
    }

    fn enter_room(&mut self) -> Result<(), Failure> {
        self.stage = Stage::Entering;
        let sdk = self.service.sdk;
        let first = NumberOptions {
            api_version: 1,
            number: 0,
        };
        // SAFETY: the search has finished; its result is only used if copied.
        self.owner = unsafe {
            let code =
                (sdk.EOS_LobbySearch_CopySearchResultByIndex)(self.search, &first, &mut self.found);
            if code != Code::SUCCESS {
                return Err(Failure::NoSuchRoom);
            }
            (sdk.EOS_LobbyDetails_GetLobbyOwner)(self.found, &NoOptions { api_version: 1 })
        };
        if self.owner.is_null() {
            return Err(Failure::NoSuchRoom);
        }
        if self.owner == self.me {
            return Err(Failure::SameComputer);
        }
        let options = JoinLobbyOptions {
            api_version: 5,
            details: self.found,
            user: self.me,
            presence: 0,
            rtc_options: null(),
            crossplay_opt_out: 0,
            rtc_join_action: 0,
        };
        // SAFETY: valid interface, options and callback.
        unsafe {
            (sdk.EOS_Lobby_JoinLobby)(
                self.service.lobby,
                &options,
                ticket(self.ticket),
                on_room_entered,
            )
        };
        Ok(())
    }

    /// The room is ours to use: start hearing about its members and connections.
    fn settle_in(&mut self) {
        self.stage = Stage::Open;
        self.inside = true;
        let sdk = self.service.sdk;
        let socket = self.socket();
        let options = SocketOptions {
            api_version: 1,
            user: self.me,
            socket: &socket,
        };
        let ticket = ticket(self.ticket);
        // SAFETY: valid interfaces, options and callbacks. They are removed again on drop.
        unsafe {
            self.members = (sdk.EOS_Lobby_AddNotifyLobbyMemberStatusReceived)(
                self.service.lobby,
                &NoOptions { api_version: 1 },
                ticket,
                on_member_status,
            );
            self.closings = (sdk.EOS_P2P_AddNotifyPeerConnectionClosed)(
                self.service.p2p,
                &options,
                ticket,
                on_connection_lost,
            );
            if self.is_host {
                self.requests = (sdk.EOS_P2P_AddNotifyPeerConnectionRequest)(
                    self.service.p2p,
                    &options,
                    ticket,
                    on_connection_wanted,
                );
            }
        }
    }

    fn hear(&mut self, news: News, events: &mut Vec<TransportEvent>) {
        let outcome = match news {
            News::RoomOpened { result, room } if self.stage == Stage::Opening => match result {
                Code::SUCCESS => {
                    log::info!("The room is open. Code {}, LobbyId {room}", self.code);
                    self.settle_in();
                    Ok(())
                }
                // Somebody else got the same code: take another one.
                Code::LOBBY_ALREADY_EXISTS => {
                    log::info!("The code {} is taken, trying another one", self.code);
                    self.code = new_room_code();
                    self.open_room()
                }
                code => Err(self.unreachable("opening a room", code)),
            },
            News::RoomFound(result) if self.stage == Stage::Searching => match result {
                Code::SUCCESS => self.enter_room(),
                Code::NOT_FOUND => Err(Failure::NoSuchRoom),
                code => Err(self.unreachable("searching", code)),
            },
            News::RoomEntered { result, room } if self.stage == Stage::Entering => match result {
                Code::SUCCESS => {
                    log::info!("Entered the room. Code {}, LobbyId {room}", self.code);
                    self.settle_in();
                    self.peers.insert(HOST, self.owner);
                    events.push(TransportEvent::Joined(HOST));
                    Ok(())
                }
                Code::LOBBY_FULL => Err(Failure::RoomFull),
                Code::NOT_FOUND => Err(Failure::NoSuchRoom),
                code => Err(self.unreachable("entering", code)),
            },
            News::MemberGone { room, user } if room == self.room() => {
                let gone = if user == self.me { self.owner } else { user };
                self.lose(gone, events);
                Ok(())
            }
            News::ConnectionWanted(user) if self.is_host && self.stage == Stage::Open => {
                self.accept(user, events);
                Ok(())
            }
            News::ConnectionLost { user, reason } => {
                log::info!("A connection was closed, reason {reason}");
                self.lose(user, events);
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(failure) = outcome {
            self.fail(failure, events);
        }
    }

    fn accept(&mut self, user: UserId, events: &mut Vec<TransportEvent>) {
        // The same player again: a new program that knows nothing of the old one's game.
        self.lose(user, events);
        let socket = self.socket();
        let options = ConnectionOptions {
            api_version: 1,
            user: self.me,
            remote: user,
            socket: &socket,
        };
        // SAFETY: valid interface and options.
        let code =
            unsafe { (self.service.sdk.EOS_P2P_AcceptConnection)(self.service.p2p, &options) };
        if code == Code::SUCCESS {
            log::info!("Computer {} connected", self.next_peer);
            self.peers.insert(self.next_peer, user);
            events.push(TransportEvent::Joined(self.next_peer));
            self.next_peer += 1;
        }
    }

    fn lose(&mut self, user: UserId, events: &mut Vec<TransportEvent>) {
        if let Some(peer) = self.peer(user) {
            self.peers.remove(&peer);
            events.push(TransportEvent::Left(peer));
        }
    }

    fn peer(&self, user: UserId) -> Option<PeerId> {
        self.peers
            .iter()
            .find(|(_, known)| **known == user)
            .map(|(peer, _)| *peer)
    }

    fn receive(&mut self, events: &mut Vec<TransportEvent>) {
        let ours = self.socket();
        let options = ReceivePacketOptions {
            api_version: 2,
            user: self.me,
            max_length: MAX_PACKET as u32,
            channel: null(),
        };
        let mut data = [0u8; MAX_PACKET];
        // Enough for every real game, and an end for a flood of packets.
        for _ in 0..2000 {
            let mut from = UserId(null_mut());
            let mut socket = SocketId::new("");
            let mut channel = 0;
            let mut length = 0;
            // SAFETY: all pointers are valid and `data` is as long as the options say.
            let code = unsafe {
                (self.service.sdk.EOS_P2P_ReceivePacket)(
                    self.service.p2p,
                    &options,
                    &mut from,
                    &mut socket,
                    &mut channel,
                    data.as_mut_ptr().cast(),
                    &mut length,
                )
            };
            if code != Code::SUCCESS {
                break;
            }
            let length = (length as usize).min(MAX_PACKET);
            if let Some(peer) = self.peer(from).filter(|_| socket.is(&ours)) {
                events.push(TransportEvent::Received(peer, data[..length].to_vec()));
            }
        }
    }
}

impl Transport for EosTransport {
    fn poll(&mut self) -> Vec<TransportEvent> {
        self.service.tick();
        let mut events = Vec::new();
        if self.stage == Stage::SigningIn {
            let outcome = match self.service.user() {
                Some(Ok(user)) => {
                    self.me = user;
                    if self.is_host {
                        self.open_room()
                    } else {
                        self.look_for_room()
                    }
                }
                Some(Err(reason)) => Err(Failure::Unreachable(reason)),
                None => Ok(()),
            };
            if let Err(failure) = outcome {
                self.fail(failure, &mut events);
            }
        }
        let news = self
            .service
            .mail
            .borrow_mut()
            .get_mut(&self.ticket)
            .map(std::mem::take)
            .unwrap_or_default();
        for news in news {
            self.hear(news, &mut events);
        }
        if self.stage == Stage::Open {
            self.receive(&mut events);
        } else if self.started.elapsed() > PATIENCE {
            self.fail(Failure::Unreachable("no answer".into()), &mut events);
        }
        events
    }

    fn send(&mut self, to: PeerId, data: &[u8], delivery: Delivery) {
        let Some(remote) = self.peers.get(&to) else {
            return;
        };
        let socket = self.socket();
        let reliable = delivery == Delivery::Reliable;
        let options = SendPacketOptions {
            api_version: 3,
            user: self.me,
            remote: *remote,
            socket: &socket,
            channel: 0,
            length: data.len() as u32,
            data: data.as_ptr().cast(),
            allow_delayed: Bool::from(reliable),
            reliability: if reliable {
                RELIABLE_ORDERED
            } else {
                UNRELIABLE_UNORDERED
            },
            disable_auto_accept: 0,
        };
        // SAFETY: valid interface and options; the data is copied during the call.
        let code = unsafe { (self.service.sdk.EOS_P2P_SendPacket)(self.service.p2p, &options) };
        if code != Code::SUCCESS && reliable {
            log::warn!(
                "online service, sending: {}",
                self.service.sdk.describe(code)
            );
        }
    }

    fn disconnect(&mut self, peer: PeerId) {
        if let Some(remote) = self.peers.remove(&peer) {
            let socket = self.socket();
            let options = ConnectionOptions {
                api_version: 1,
                user: self.me,
                remote,
                socket: &socket,
            };
            // SAFETY: valid interface and options.
            unsafe { (self.service.sdk.EOS_P2P_CloseConnection)(self.service.p2p, &options) };
        }
    }

    fn room_code(&self) -> Option<String> {
        self.inside.then(|| self.code.clone())
    }

    fn room_id(&self) -> Option<String> {
        self.inside.then(|| self.room())
    }
}

impl Drop for EosTransport {
    fn drop(&mut self) {
        let service = &self.service;
        let sdk = service.sdk;
        // SAFETY: the interfaces live as long as the service, and every handle and notification
        // released here was made by this room and is not used again.
        unsafe {
            if self.inside {
                (sdk.EOS_Lobby_RemoveNotifyLobbyMemberStatusReceived)(service.lobby, self.members);
                (sdk.EOS_P2P_RemoveNotifyPeerConnectionClosed)(service.p2p, self.closings);
                if self.is_host {
                    (sdk.EOS_P2P_RemoveNotifyPeerConnectionRequest)(service.p2p, self.requests);
                }
                let socket = self.socket();
                let options = SocketOptions {
                    api_version: 1,
                    user: self.me,
                    socket: &socket,
                };
                (sdk.EOS_P2P_CloseConnections)(service.p2p, &options);
            }
            // A request may still be using them; then they are better lost than freed too early.
            if !matches!(self.stage, Stage::Searching | Stage::Entering) {
                if !self.found.is_null() {
                    (sdk.EOS_LobbyDetails_Release)(self.found);
                }
                if !self.search.is_null() {
                    (sdk.EOS_LobbySearch_Release)(self.search);
                }
            }
        }
        if self.inside {
            service.leave(&self.room(), self.is_host);
        }
        service.mail.borrow_mut().remove(&self.ticket);
    }
}
