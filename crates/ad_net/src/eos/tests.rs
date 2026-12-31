//! The room logic against a small imitation of the service that runs inside the test.

use super::*;
use crate::{End, Session, Status};
use ad_core::Vec3;
use ad_world::World;

type Answer = Box<dyn FnOnce() + Send>;

struct Lobby {
    owner: usize,
    members: Vec<usize>,
    limit: usize,
}

struct Packet {
    from: usize,
    to: usize,
    socket: SocketId,
    data: Vec<u8>,
}

/// Something a computer listens to: whose, its ticket and the function to call.
struct Listener<T> {
    computer: usize,
    ticket: usize,
    call: Callback<T>,
}

#[derive(Default)]
struct Cloud {
    known_devices: Vec<usize>,
    users: Vec<usize>,
    lobbies: HashMap<String, Lobby>,
    /// What each computer hears on its next tick.
    answers: Vec<(usize, Answer)>,
    /// Who has agreed to talk to whom.
    accepted: Vec<(usize, usize)>,
    packets: Vec<Packet>,
    members: Vec<Listener<MemberStatusInfo>>,
    requests: Vec<Listener<ConnectionRequestInfo>>,
    closings: Vec<Listener<ConnectionClosedInfo>>,
}

static CLOUD: Mutex<Option<Cloud>> = Mutex::new(None);

fn cloud<R>(work: impl FnOnce(&mut Cloud) -> R) -> R {
    work(CLOUD.lock().unwrap().get_or_insert_default())
}

impl Cloud {
    /// Calls `call` on the computer's next tick with a structure made at that moment.
    fn answer<T: 'static>(
        &mut self,
        computer: usize,
        call: Callback<T>,
        info: impl FnOnce() -> T + Send + 'static,
    ) {
        self.answers
            .push((computer, Box::new(move || call(&info()))));
    }

    fn lobby_answer(
        &mut self,
        computer: usize,
        call: Callback<LobbyInfo>,
        ticket: Handle,
        result: Code,
        id: String,
    ) {
        let ticket = ticket as usize;
        let id = CString::new(id).unwrap();
        self.answers.push((
            computer,
            Box::new(move || {
                call(&LobbyInfo {
                    result,
                    client_data: ticket as Handle,
                    lobby_id: id.as_ptr(),
                });
            }),
        ));
    }

    fn tell_member(&mut self, computer: usize, lobby: &str, about: usize, status: i32) {
        let calls: Vec<_> = self
            .members
            .iter()
            .filter(|l| l.computer == computer)
            .map(|l| (l.ticket, l.call))
            .collect();
        for (ticket, call) in calls {
            let id = CString::new(lobby).unwrap();
            self.answers.push((
                computer,
                Box::new(move || {
                    call(&MemberStatusInfo {
                        client_data: ticket as Handle,
                        lobby_id: id.as_ptr(),
                        user: user(about),
                        status,
                    });
                }),
            ));
        }
    }

    fn close(&mut self, a: usize, b: usize) {
        let before = self.accepted.len();
        self.accepted.retain(|pair| *pair != (a, b) && *pair != (b, a));
        self.packets.retain(|p| (p.from, p.to) != (b, a));
        if self.accepted.len() == before {
            return;
        }
        for i in 0..self.closings.len() {
            let Listener {
                computer,
                ticket,
                call,
            } = self.closings[i];
            if computer == b {
                self.answer(b, call, move || ConnectionClosedInfo {
                    client_data: ticket as Handle,
                    user: user(b),
                    remote: user(a),
                    socket: null(),
                    reason: 2,
                });
            }
        }
    }
}

/// Interfaces, tokens and users of a computer are all just its number.
fn user(computer: usize) -> UserId {
    UserId(computer as Handle)
}

fn text(text: Text) -> String {
    unsafe { read_text(text) }
}

static FAKE: Sdk = Sdk {
    EOS_Initialize: initialize,
    EOS_Shutdown: shutdown,
    EOS_Logging_SetCallback: set_callback,
    EOS_Logging_SetLogLevel: set_level,
    EOS_EResult_ToString: to_string,
    EOS_EResult_IsOperationComplete: is_complete,
    EOS_Platform_Create: platform_create,
    EOS_Platform_Release: nothing,
    EOS_Platform_Tick: platform_tick,
    EOS_Platform_GetConnectInterface: same,
    EOS_Platform_GetLobbyInterface: same,
    EOS_Platform_GetP2PInterface: same,
    EOS_Connect_CreateDeviceId: create_device,
    EOS_Connect_Login: login,
    EOS_Connect_CreateUser: create_user,
    EOS_Connect_AddNotifyAuthExpiration: on_expiration,
    EOS_Lobby_CreateLobby: create_lobby,
    EOS_Lobby_DestroyLobby: leave_lobby,
    EOS_Lobby_JoinLobby: join_lobby,
    EOS_Lobby_LeaveLobby: leave_lobby,
    EOS_Lobby_AddNotifyLobbyMemberStatusReceived: on_members,
    EOS_Lobby_RemoveNotifyLobbyMemberStatusReceived: forget_members,
    EOS_Lobby_CreateLobbySearch: create_search,
    EOS_LobbySearch_SetLobbyId: set_lobby,
    EOS_LobbySearch_Find: find,
    EOS_LobbySearch_CopySearchResultByIndex: copy_result,
    EOS_LobbySearch_Release: release_text,
    EOS_LobbyDetails_GetLobbyOwner: get_owner,
    EOS_LobbyDetails_Release: release_text,
    EOS_P2P_SendPacket: send,
    EOS_P2P_ReceivePacket: receive,
    EOS_P2P_AcceptConnection: accept,
    EOS_P2P_CloseConnection: close,
    EOS_P2P_CloseConnections: close_all,
    EOS_P2P_AddNotifyPeerConnectionRequest: on_requests,
    EOS_P2P_RemoveNotifyPeerConnectionRequest: forget_requests,
    EOS_P2P_AddNotifyPeerConnectionClosed: on_closings,
    EOS_P2P_RemoveNotifyPeerConnectionClosed: forget_closings,
};

extern "system" fn initialize(_: *const InitializeOptions) -> Code {
    Code::SUCCESS
}
extern "system" fn shutdown() -> Code {
    Code::SUCCESS
}
extern "system" fn set_callback(_: Callback<LogMessage>) -> Code {
    Code::SUCCESS
}
extern "system" fn set_level(_: i32, _: i32) -> Code {
    Code::SUCCESS
}
extern "system" fn to_string(_: Code) -> Text {
    c"a fake result".as_ptr()
}
extern "system" fn is_complete(_: Code) -> Bool {
    1
}
extern "system" fn nothing(_: Handle) {}
extern "system" fn same(platform: Handle) -> Handle {
    platform
}

extern "system" fn platform_create(options: *const PlatformOptions) -> Handle {
    let options = unsafe { &*options };
    assert_eq!(options.api_version, 15);
    assert_eq!(options.flags, 6, "the service must not show anything");
    text(options.client_id).parse::<usize>().unwrap() as Handle
}

extern "system" fn platform_tick(platform: Handle) {
    let ours = cloud(|cloud| {
        let (ours, others) = cloud
            .answers
            .drain(..)
            .partition(|(computer, _)| *computer == platform as usize);
        cloud.answers = others;
        ours
    });
    let ours: Vec<(usize, Answer)> = ours;
    for (_, answer) in ours {
        answer();
    }
}

extern "system" fn create_device(
    computer: Handle,
    options: *const CreateDeviceIdOptions,
    ticket: Handle,
    call: Callback<DoneInfo>,
) {
    assert_eq!(text(unsafe { &*options }.device_model), "PC Windows");
    let (computer, ticket) = (computer as usize, ticket as usize);
    cloud(|cloud| {
        let result = if cloud.known_devices.contains(&computer) {
            Code::DUPLICATE_NOT_ALLOWED
        } else {
            cloud.known_devices.push(computer);
            Code::SUCCESS
        };
        cloud.answer(computer, call, move || DoneInfo {
            result,
            client_data: ticket as Handle,
        });
    });
}

extern "system" fn login(
    computer: Handle,
    options: *const LoginOptions,
    ticket: Handle,
    call: Callback<LoginInfo>,
) {
    let options = unsafe { &*options };
    let (credentials, player) = unsafe { (&*options.credentials, &*options.user) };
    assert_eq!((credentials.api_version, credentials.kind), (1, 10));
    assert!(credentials.token.is_null());
    assert_eq!(text(player.display_name), "Player");
    let (computer, ticket) = (computer as usize, ticket as usize);
    cloud(|cloud| {
        let known = cloud.users.contains(&computer);
        cloud.answer(computer, call, move || LoginInfo {
            result: if known {
                Code::SUCCESS
            } else {
                Code::INVALID_USER
            },
            client_data: ticket as Handle,
            user: user(if known { computer } else { 0 }),
            continuance: if known { null_mut() } else { computer as Handle },
        });
    });
}

extern "system" fn create_user(
    computer: Handle,
    options: *const CreateUserOptions,
    ticket: Handle,
    call: Callback<CreateUserInfo>,
) {
    assert_eq!(unsafe { &*options }.continuance, computer);
    let (computer, ticket) = (computer as usize, ticket as usize);
    cloud(|cloud| {
        cloud.users.push(computer);
        cloud.answer(computer, call, move || CreateUserInfo {
            result: Code::SUCCESS,
            client_data: ticket as Handle,
            user: user(computer),
        });
    });
}

extern "system" fn on_expiration(
    _: Handle,
    _: *const NoOptions,
    _: Handle,
    _: Callback<AuthExpirationInfo>,
) -> NotificationId {
    1
}

extern "system" fn create_lobby(
    computer: Handle,
    options: *const CreateLobbyOptions,
    ticket: Handle,
    call: Callback<LobbyInfo>,
) {
    let options = unsafe { &*options };
    assert_eq!((options.api_version, options.permission), (10, 0));
    assert_eq!(options.disable_host_migration, 1);
    let id = text(options.lobby_id);
    let computer = computer as usize;
    assert_eq!(options.user, user(computer));
    cloud(|cloud| {
        let result = if cloud.lobbies.contains_key(&id) {
            Code::LOBBY_ALREADY_EXISTS
        } else {
            cloud.lobbies.insert(
                id.clone(),
                Lobby {
                    owner: computer,
                    members: vec![computer],
                    limit: options.max_members as usize,
                },
            );
            Code::SUCCESS
        };
        cloud.lobby_answer(computer, call, ticket, result, id);
    });
}

extern "system" fn join_lobby(
    computer: Handle,
    options: *const JoinLobbyOptions,
    ticket: Handle,
    call: Callback<LobbyInfo>,
) {
    let options = unsafe { &*options };
    assert_eq!(options.api_version, 5);
    let id = text(options.details.cast());
    let computer = computer as usize;
    cloud(|cloud| {
        let result = match cloud.lobbies.get_mut(&id) {
            None => Code::NOT_FOUND,
            Some(lobby) if lobby.members.len() >= lobby.limit => Code::LOBBY_FULL,
            Some(lobby) => {
                lobby.members.push(computer);
                Code::SUCCESS
            }
        };
        cloud.lobby_answer(computer, call, ticket, result, id);
    });
}

extern "system" fn leave_lobby(
    computer: Handle,
    options: *const UserLobbyOptions,
    ticket: Handle,
    call: Callback<LobbyInfo>,
) {
    let id = text(unsafe { &*options }.lobby_id);
    let computer = computer as usize;
    cloud(|cloud| {
        let mut others = Vec::new();
        let mut closed = false;
        if let Some(lobby) = cloud.lobbies.get_mut(&id) {
            lobby.members.retain(|m| *m != computer);
            others = lobby.members.clone();
            closed = lobby.owner == computer;
        }
        if closed {
            cloud.lobbies.remove(&id);
        }
        for other in others {
            let (about, status) = if closed { (other, 5) } else { (computer, 1) };
            cloud.tell_member(other, &id, about, status);
        }
        cloud.lobby_answer(computer, call, ticket, Code::SUCCESS, id);
    });
}

extern "system" fn on_members(
    computer: Handle,
    _: *const NoOptions,
    ticket: Handle,
    call: Callback<MemberStatusInfo>,
) -> NotificationId {
    let (computer, ticket) = (computer as usize, ticket as usize);
    cloud(|cloud| {
        cloud.members.push(Listener {
            computer,
            ticket,
            call,
        });
    });
    ticket as u64
}
extern "system" fn forget_members(_: Handle, id: NotificationId) {
    cloud(|cloud| cloud.members.retain(|l| l.ticket as u64 != id));
}

/// Searches and found lobbies are the lobby's id as a C text.
extern "system" fn create_search(_: Handle, _: *const NumberOptions, out: *mut Handle) -> Code {
    unsafe { *out = CString::default().into_raw().cast() };
    Code::SUCCESS
}
extern "system" fn set_lobby(search: Handle, options: *const SetLobbyIdOptions) -> Code {
    // The imitation keeps the wanted id beside the handle.
    let id = text(unsafe { &*options }.lobby_id);
    SEARCHES.lock().unwrap().push((search as usize, id));
    Code::SUCCESS
}
static SEARCHES: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());

fn wanted(search: Handle) -> String {
    let searches = SEARCHES.lock().unwrap();
    let found = searches.iter().rev().find(|(s, _)| *s == search as usize);
    found.unwrap().1.clone()
}

extern "system" fn find(
    search: Handle,
    options: *const FindOptions,
    ticket: Handle,
    call: Callback<DoneInfo>,
) {
    let computer = unsafe { &*options }.user.0 as usize;
    let (id, ticket) = (wanted(search), ticket as usize);
    cloud(|cloud| {
        let result = if cloud.lobbies.contains_key(&id) {
            Code::SUCCESS
        } else {
            Code::NOT_FOUND
        };
        cloud.answer(computer, call, move || DoneInfo {
            result,
            client_data: ticket as Handle,
        });
    });
}
extern "system" fn copy_result(search: Handle, _: *const NumberOptions, out: *mut Handle) -> Code {
    let id = CString::new(wanted(search)).unwrap();
    unsafe { *out = id.into_raw().cast() };
    Code::SUCCESS
}
extern "system" fn get_owner(found: Handle, _: *const NoOptions) -> UserId {
    let id = text(found.cast());
    cloud(|cloud| user(cloud.lobbies.get(&id).map_or(0, |lobby| lobby.owner)))
}
extern "system" fn release_text(handle: Handle) {
    drop(unsafe { CString::from_raw(handle.cast()) });
}

extern "system" fn send(computer: Handle, options: *const SendPacketOptions) -> Code {
    let options = unsafe { &*options };
    assert_eq!(options.api_version, 3);
    let (from, to) = (computer as usize, options.remote.0 as usize);
    let socket = unsafe { *options.socket };
    let data = unsafe { std::slice::from_raw_parts(options.data.cast(), options.length as usize) };
    cloud(|cloud| {
        if !cloud.accepted.contains(&(from, to)) {
            cloud.accepted.push((from, to));
        }
        if !cloud.accepted.contains(&(to, from)) {
            for i in 0..cloud.requests.len() {
                let Listener {
                    computer,
                    ticket,
                    call,
                } = cloud.requests[i];
                if computer == to {
                    cloud.answer(to, call, move || ConnectionRequestInfo {
                        client_data: ticket as Handle,
                        user: user(to),
                        remote: user(from),
                        socket: null(),
                    });
                }
            }
            if options.allow_delayed == 0 {
                return;
            }
        }
        cloud.packets.push(Packet {
            from,
            to,
            socket,
            data: data.to_vec(),
        });
    });
    Code::SUCCESS
}

extern "system" fn receive(
    computer: Handle,
    options: *const ReceivePacketOptions,
    from: *mut UserId,
    socket: *mut SocketId,
    _: *mut u8,
    data: *mut std::ffi::c_void,
    length: *mut u32,
) -> Code {
    let limit = unsafe { &*options }.max_length as usize;
    let to = computer as usize;
    cloud(|cloud| {
        let next = cloud
            .packets
            .iter()
            .position(|p| p.to == to && cloud.accepted.contains(&(to, p.from)));
        let Some(next) = next else {
            return Code::NOT_FOUND;
        };
        let packet = cloud.packets.remove(next);
        assert!(packet.data.len() <= limit);
        unsafe {
            *from = user(packet.from);
            *socket = packet.socket;
            *length = packet.data.len() as u32;
            std::ptr::copy_nonoverlapping(packet.data.as_ptr(), data.cast(), packet.data.len());
        }
        Code::SUCCESS
    })
}

extern "system" fn accept(computer: Handle, options: *const ConnectionOptions) -> Code {
    let pair = (computer as usize, unsafe { &*options }.remote.0 as usize);
    cloud(|cloud| {
        if !cloud.accepted.contains(&pair) {
            cloud.accepted.push(pair);
        }
    });
    Code::SUCCESS
}
extern "system" fn close(computer: Handle, options: *const ConnectionOptions) -> Code {
    let remote = unsafe { &*options }.remote.0 as usize;
    cloud(|cloud| cloud.close(computer as usize, remote));
    Code::SUCCESS
}
extern "system" fn close_all(computer: Handle, _: *const SocketOptions) -> Code {
    let computer = computer as usize;
    cloud(|cloud| {
        let partners: Vec<usize> = cloud
            .accepted
            .iter()
            .filter(|(a, b)| *a == computer || *b == computer)
            .map(|(a, b)| if *a == computer { *b } else { *a })
            .collect();
        for partner in partners {
            cloud.close(computer, partner);
        }
    });
    Code::SUCCESS
}

extern "system" fn on_requests(
    computer: Handle,
    options: *const SocketOptions,
    ticket: Handle,
    call: Callback<ConnectionRequestInfo>,
) -> NotificationId {
    assert!(!unsafe { &*options }.socket.is_null());
    let (computer, ticket) = (computer as usize, ticket as usize);
    cloud(|cloud| {
        cloud.requests.push(Listener {
            computer,
            ticket,
            call,
        });
    });
    ticket as u64
}
extern "system" fn forget_requests(_: Handle, id: NotificationId) {
    cloud(|cloud| cloud.requests.retain(|l| l.ticket as u64 != id));
}
extern "system" fn on_closings(
    computer: Handle,
    _: *const SocketOptions,
    ticket: Handle,
    call: Callback<ConnectionClosedInfo>,
) -> NotificationId {
    let (computer, ticket) = (computer as usize, ticket as usize);
    cloud(|cloud| {
        cloud.closings.push(Listener {
            computer,
            ticket,
            call,
        });
    });
    ticket as u64
}
extern "system" fn forget_closings(_: Handle, id: NotificationId) {
    cloud(|cloud| cloud.closings.retain(|l| l.ticket as u64 != id));
}

// ---------------------------------------------------------------- tests

/// The program on computer `number`. Every test uses its own numbers, as they share the cloud.
fn program(number: usize) -> Online {
    let keys = OnlineKeys {
        product_id: "p".into(),
        sandbox_id: "s".into(),
        deployment_id: "0123456789abcdef".into(),
        client_id: number.to_string(),
        client_secret: "c".into(),
    };
    Online(Rc::new(Service::start(&FAKE, &keys).unwrap()))
}

fn poll(room: &mut EosTransport, times: usize) -> Vec<TransportEvent> {
    (0..times).flat_map(|_| room.poll()).collect()
}

#[test]
fn a_whole_game_through_the_service() {
    let mut level = World::new("Online");
    for (i, name) in ["Player", "Player_2"].into_iter().enumerate() {
        level.spawn_player_actor(name, Vec3::new(i as f32 * 3.0, 0.9, 0.0));
    }
    let (home, away) = (program(1), program(2));
    let mut worlds = [level.clone(), level.clone()];
    let mut host = Session::host(Box::new(home.host(2)), &level, "Ania");
    assert_eq!(host.room_code(), None);
    for _ in 0..10 {
        host.before_step(&mut worlds[0], 0.0);
    }
    let code = host.room_code().expect("the room is open");
    assert_eq!(code.len(), 5);
    assert!(cloud(|cloud| cloud
        .lobbies
        .contains_key(&format!("89abcdef{code}"))));

    let mut guest = Session::join(Box::new(away.join(&code)), &level, "Kuba");
    let mut now = 0.0;
    let mut play = |host: &mut Session, guest: &mut Session, seconds: f64| {
        let end = now + seconds;
        while now < end {
            now += 1.0 / 60.0;
            for (session, world) in [&mut *host, &mut *guest].into_iter().zip(&mut worlds) {
                session.before_step(world, now);
                session.after_step(world, &[]);
            }
        }
    };
    play(&mut host, &mut guest, 1.0);
    assert_eq!(*guest.status(), Status::Waiting);
    host.start();
    play(&mut host, &mut guest, 1.0);
    for session in [&host, &guest] {
        assert_eq!(*session.status(), Status::Playing);
        let players: Vec<_> = session.players().collect();
        assert_eq!(players, [(0, "Ania"), (1, "Kuba")]);
    }

    drop(host);
    home.tick();
    let mut world = level.clone();
    guest.before_step(&mut world, 2.1);
    assert_eq!(*guest.status(), Status::Ended(End::HostLeft));
    drop(guest);
    home.tick();
    assert!(cloud(|cloud| !cloud
        .lobbies
        .contains_key(&format!("89abcdef{code}"))));
}

#[test]
fn rooms_that_cannot_be_entered_say_why() {
    let failure = |room: &mut EosTransport| match poll(room, 10).pop() {
        Some(TransportEvent::Failed(failure)) => failure,
        other => panic!("{other:?} instead of a failure"),
    };
    let home = program(11);
    let mut room = home.host(2);
    poll(&mut room, 10);
    let code = room.room_code().unwrap();
    assert_eq!(
        failure(&mut program(12).join("AAAAA")),
        Failure::NoSuchRoom
    );
    assert_eq!(failure(&mut program(11).join(&code)), Failure::SameComputer);

    let second = program(12);
    let mut place = second.join(&code);
    assert_eq!(poll(&mut place, 10), [TransportEvent::Joined(HOST)]);
    let third = program(13);
    assert_eq!(failure(&mut third.join(&code)), Failure::RoomFull);

    // The place is free again once the second player leaves.
    drop(place);
    second.tick();
    let mut place = third.join(&code);
    assert_eq!(poll(&mut place, 10), [TransportEvent::Joined(HOST)]);
}

#[test]
fn a_taken_code_is_replaced_and_an_abandoned_room_is_closed() {
    let home = program(21);
    let mut room = home.host(4);
    let first = room.code.clone();
    let lobby = Lobby {
        owner: 99,
        members: vec![99],
        limit: 4,
    };
    cloud(|cloud| cloud.lobbies.insert(room.room(), lobby));
    poll(&mut room, 10);
    let code = room.room_code().expect("open under another code");
    assert_ne!(code, first);

    // Changing one's mind while the room is still being opened.
    let mut hasty = home.host(4);
    poll(&mut hasty, 1);
    let name = hasty.room();
    drop(hasty);
    for _ in 0..3 {
        home.tick();
    }
    assert!(cloud(|cloud| !cloud.lobbies.contains_key(&name)));
}

#[test]
fn keys_are_checked_before_use() {
    let folder = std::env::temp_dir().join(format!("ad_net_keys_{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let read = |text: &str| {
        std::fs::write(folder.join(OnlineKeys::FILE), text).unwrap();
        OnlineKeys::of_project(&folder)
    };
    assert!(matches!(OnlineKeys::of_project(&folder), Ok(None)));
    assert!(matches!(read(r#"{"product_id":"","sandbox_id":""}"#), Ok(None)));
    let half = read(r#"{"product_id":"a","sandbox_id":"b","deployment_id":"c"}"#);
    let error = half.err().unwrap();
    assert!(error.contains("client_id, client_secret"), "{error}");
    let whole = "\u{feff}{\"product_id\":\"a\",\"sandbox_id\":\"b\",\"deployment_id\":\"c\",
        \"client_id\":\"d\",\"client_secret\":\"e\"}";
    assert!(matches!(read(whole), Ok(Some(_))));
    std::fs::remove_dir_all(&folder).unwrap();
}
