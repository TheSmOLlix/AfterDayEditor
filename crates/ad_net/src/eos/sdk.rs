//! The parts of the Epic Online Services SDK 1.19 the engine uses, loaded from its DLL.
//!
//! Names and layouts follow the C headers. The test at the end compares them with numbers printed
//! by a C compiler.

use std::ffi::{c_char, c_void, CStr};
use std::path::Path;

use libloading::Library;

pub type Bool = i32;
pub type Handle = *mut c_void;
pub type Text = *const c_char;
pub type NotificationId = u64;

pub const MAX_PACKET: usize = 1170;
pub const DEVICE_ID_TOKEN: i32 = 10;
pub const PUBLIC_ADVERTISED: i32 = 0;
pub const UNRELIABLE_UNORDERED: i32 = 0;
pub const RELIABLE_ORDERED: i32 = 2;
pub const MEMBER_JOINED: i32 = 0;
pub const MEMBER_PROMOTED: i32 = 4;
pub const ALL_LOG_CATEGORIES: i32 = 0x7fff_ffff;
pub const LOG_WARNING: i32 = 300;
/// No window of the service may ever appear over the game.
pub const DISABLE_OVERLAYS: u64 = 0x2 | 0x4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct Code(pub i32);

impl Code {
    pub const SUCCESS: Self = Self(0);
    pub const INVALID_USER: Self = Self(3);
    pub const ALREADY_CONFIGURED: Self = Self(15);
    pub const NOT_FOUND: Self = Self(18);
    pub const DUPLICATE_NOT_ALLOWED: Self = Self(24);
    pub const LOBBY_ALREADY_EXISTS: Self = Self(9002);
    pub const LOBBY_FULL: Self = Self(9004);
}

/// A player at the service. The SDK gives the same user the same handle for as long as it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct UserId(pub Handle);

impl UserId {
    pub fn is_null(self) -> bool {
        self.0.is_null()
    }
}

#[repr(C)]
pub struct InitializeOptions {
    pub api_version: i32,
    pub allocate: *const c_void,
    pub reallocate: *const c_void,
    pub release: *const c_void,
    pub product_name: Text,
    pub product_version: Text,
    pub reserved: *const c_void,
    pub system_options: *const c_void,
    pub thread_affinity: *const c_void,
}

#[repr(C)]
pub struct PlatformOptions {
    pub api_version: i32,
    pub reserved: *const c_void,
    pub product_id: Text,
    pub sandbox_id: Text,
    pub client_id: Text,
    pub client_secret: Text,
    pub is_server: Bool,
    pub encryption_key: Text,
    pub country: Text,
    pub locale: Text,
    pub deployment_id: Text,
    pub flags: u64,
    pub cache_directory: Text,
    pub tick_budget_ms: u32,
    pub rtc_options: *const c_void,
    pub integrated_platforms: Handle,
    pub system_options: *const c_void,
    pub network_timeout: *const f64,
}

#[repr(C)]
pub struct LogMessage {
    pub category: Text,
    pub message: Text,
    pub level: i32,
}

#[repr(C)]
pub struct Credentials {
    pub api_version: i32,
    pub token: Text,
    pub kind: i32,
}

#[repr(C)]
pub struct UserLoginInfo {
    pub api_version: i32,
    pub display_name: Text,
    pub nsa_id_token: Text,
}

#[repr(C)]
pub struct LoginOptions {
    pub api_version: i32,
    pub credentials: *const Credentials,
    pub user: *const UserLoginInfo,
}

#[repr(C)]
pub struct LoginInfo {
    pub result: Code,
    pub client_data: Handle,
    pub user: UserId,
    pub continuance: Handle,
}

#[repr(C)]
pub struct CreateUserOptions {
    pub api_version: i32,
    pub continuance: Handle,
}

#[repr(C)]
pub struct CreateUserInfo {
    pub result: Code,
    pub client_data: Handle,
    pub user: UserId,
}

#[repr(C)]
pub struct CreateDeviceIdOptions {
    pub api_version: i32,
    pub device_model: Text,
}

#[repr(C)]
pub struct AuthExpirationInfo {
    pub client_data: Handle,
    pub user: UserId,
}

/// Input of functions that take nothing but their version.
#[repr(C)]
pub struct NoOptions {
    pub api_version: i32,
}

/// What operations without a product answer.
#[repr(C)]
pub struct DoneInfo {
    pub result: Code,
    pub client_data: Handle,
}

#[repr(C)]
pub struct CreateLobbyOptions {
    pub api_version: i32,
    pub user: UserId,
    pub max_members: u32,
    pub permission: i32,
    pub presence: Bool,
    pub allow_invites: Bool,
    pub bucket: Text,
    pub disable_host_migration: Bool,
    pub enable_rtc_room: Bool,
    pub rtc_options: *const c_void,
    pub lobby_id: Text,
    pub enable_join_by_id: Bool,
    pub rejoin_needs_invite: Bool,
    pub platforms: *const u32,
    pub platform_count: u32,
    pub crossplay_opt_out: Bool,
    pub rtc_join_action: i32,
}

/// Leaving, destroying: one user, one lobby.
#[repr(C)]
pub struct UserLobbyOptions {
    pub api_version: i32,
    pub user: UserId,
    pub lobby_id: Text,
}

/// What creating, joining, leaving and destroying a lobby answer.
#[repr(C)]
pub struct LobbyInfo {
    pub result: Code,
    pub client_data: Handle,
    pub lobby_id: Text,
}

#[repr(C)]
pub struct JoinLobbyOptions {
    pub api_version: i32,
    pub details: Handle,
    pub user: UserId,
    pub presence: Bool,
    pub rtc_options: *const c_void,
    pub crossplay_opt_out: Bool,
    pub rtc_join_action: i32,
}

#[repr(C)]
pub struct MemberStatusInfo {
    pub client_data: Handle,
    pub lobby_id: Text,
    pub user: UserId,
    pub status: i32,
}

/// Input of functions that take one number: search size, result index.
#[repr(C)]
pub struct NumberOptions {
    pub api_version: i32,
    pub number: u32,
}

#[repr(C)]
pub struct SetLobbyIdOptions {
    pub api_version: i32,
    pub lobby_id: Text,
}

#[repr(C)]
pub struct FindOptions {
    pub api_version: i32,
    pub user: UserId,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct SocketId {
    pub api_version: i32,
    pub name: [u8; 33],
}

impl SocketId {
    /// Names are cut at 32 characters.
    pub fn new(name: &str) -> Self {
        let mut bytes = [0; 33];
        let length = name.len().min(32);
        bytes[..length].copy_from_slice(&name.as_bytes()[..length]);
        Self {
            api_version: 1,
            name: bytes,
        }
    }

    pub fn is(&self, other: &Self) -> bool {
        CStr::from_bytes_until_nul(&self.name) == CStr::from_bytes_until_nul(&other.name)
    }
}

#[repr(C)]
pub struct SendPacketOptions {
    pub api_version: i32,
    pub user: UserId,
    pub remote: UserId,
    pub socket: *const SocketId,
    pub channel: u8,
    pub length: u32,
    pub data: *const c_void,
    pub allow_delayed: Bool,
    pub reliability: i32,
    pub disable_auto_accept: Bool,
}

#[repr(C)]
pub struct ReceivePacketOptions {
    pub api_version: i32,
    pub user: UserId,
    pub max_length: u32,
    pub channel: *const u8,
}

/// Listening on, or closing, everything on one socket.
#[repr(C)]
pub struct SocketOptions {
    pub api_version: i32,
    pub user: UserId,
    pub socket: *const SocketId,
}

/// Accepting or closing the connection with one player.
#[repr(C)]
pub struct ConnectionOptions {
    pub api_version: i32,
    pub user: UserId,
    pub remote: UserId,
    pub socket: *const SocketId,
}

#[repr(C)]
pub struct ConnectionRequestInfo {
    pub client_data: Handle,
    pub user: UserId,
    pub remote: UserId,
    pub socket: *const SocketId,
}

#[repr(C)]
pub struct ConnectionClosedInfo {
    pub client_data: Handle,
    pub user: UserId,
    pub remote: UserId,
    pub socket: *const SocketId,
    pub reason: i32,
}

pub type Callback<T> = extern "system" fn(*const T);

macro_rules! functions {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        pub struct Sdk {
            $(pub $name: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)*
        }

        impl Sdk {
            unsafe fn find_all(library: &Library) -> Result<Self, libloading::Error> {
                Ok(Self {
                    $($name: *unsafe {
                        library.get(concat!(stringify!($name), "\0").as_bytes())
                    }?,)*
                })
            }
        }
    };
}

functions! {
    EOS_Initialize(*const InitializeOptions) -> Code;
    EOS_Shutdown() -> Code;
    EOS_Logging_SetCallback(Callback<LogMessage>) -> Code;
    EOS_Logging_SetLogLevel(i32, i32) -> Code;
    EOS_EResult_ToString(Code) -> Text;
    EOS_EResult_IsOperationComplete(Code) -> Bool;
    EOS_Platform_Create(*const PlatformOptions) -> Handle;
    EOS_Platform_Release(Handle);
    EOS_Platform_Tick(Handle);
    EOS_Platform_GetConnectInterface(Handle) -> Handle;
    EOS_Platform_GetLobbyInterface(Handle) -> Handle;
    EOS_Platform_GetP2PInterface(Handle) -> Handle;
    EOS_Connect_CreateDeviceId(Handle, *const CreateDeviceIdOptions, Handle, Callback<DoneInfo>);
    EOS_Connect_Login(Handle, *const LoginOptions, Handle, Callback<LoginInfo>);
    EOS_Connect_CreateUser(Handle, *const CreateUserOptions, Handle, Callback<CreateUserInfo>);
    EOS_Connect_AddNotifyAuthExpiration(Handle, *const NoOptions, Handle, Callback<AuthExpirationInfo>) -> NotificationId;
    EOS_Lobby_CreateLobby(Handle, *const CreateLobbyOptions, Handle, Callback<LobbyInfo>);
    EOS_Lobby_DestroyLobby(Handle, *const UserLobbyOptions, Handle, Callback<LobbyInfo>);
    EOS_Lobby_JoinLobby(Handle, *const JoinLobbyOptions, Handle, Callback<LobbyInfo>);
    EOS_Lobby_LeaveLobby(Handle, *const UserLobbyOptions, Handle, Callback<LobbyInfo>);
    EOS_Lobby_AddNotifyLobbyMemberStatusReceived(Handle, *const NoOptions, Handle, Callback<MemberStatusInfo>) -> NotificationId;
    EOS_Lobby_RemoveNotifyLobbyMemberStatusReceived(Handle, NotificationId);
    EOS_Lobby_CreateLobbySearch(Handle, *const NumberOptions, *mut Handle) -> Code;
    EOS_LobbySearch_SetLobbyId(Handle, *const SetLobbyIdOptions) -> Code;
    EOS_LobbySearch_Find(Handle, *const FindOptions, Handle, Callback<DoneInfo>);
    EOS_LobbySearch_CopySearchResultByIndex(Handle, *const NumberOptions, *mut Handle) -> Code;
    EOS_LobbySearch_Release(Handle);
    EOS_LobbyDetails_GetLobbyOwner(Handle, *const NoOptions) -> UserId;
    EOS_LobbyDetails_Release(Handle);
    EOS_P2P_SendPacket(Handle, *const SendPacketOptions) -> Code;
    EOS_P2P_ReceivePacket(Handle, *const ReceivePacketOptions, *mut UserId, *mut SocketId, *mut u8, *mut c_void, *mut u32) -> Code;
    EOS_P2P_AcceptConnection(Handle, *const ConnectionOptions) -> Code;
    EOS_P2P_CloseConnection(Handle, *const ConnectionOptions) -> Code;
    EOS_P2P_CloseConnections(Handle, *const SocketOptions) -> Code;
    EOS_P2P_AddNotifyPeerConnectionRequest(Handle, *const SocketOptions, Handle, Callback<ConnectionRequestInfo>) -> NotificationId;
    EOS_P2P_RemoveNotifyPeerConnectionRequest(Handle, NotificationId);
    EOS_P2P_AddNotifyPeerConnectionClosed(Handle, *const SocketOptions, Handle, Callback<ConnectionClosedInfo>) -> NotificationId;
    EOS_P2P_RemoveNotifyPeerConnectionClosed(Handle, NotificationId);
}

impl Sdk {
    pub fn load(path: &Path) -> Result<Self, libloading::Error> {
        // SAFETY: the file is the EOS SDK, whose functions have the types listed above.
        unsafe {
            let library = Library::new(path)?;
            let sdk = Self::find_all(&library)?;
            // Its threads run until the program ends, so the code has to stay in memory.
            std::mem::forget(library);
            Ok(sdk)
        }
    }

    pub fn describe(&self, code: Code) -> String {
        // SAFETY: the SDK returns a static text for every number.
        unsafe { read_text((self.EOS_EResult_ToString)(code)) }
    }
}

/// # Safety
/// `text` is null or a C text that stays valid during the call.
pub unsafe fn read_text(text: Text) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The numbers come from `sizeof` and `offsetof` in a C program built with the SDK's headers.
    #[test]
    fn layouts_match_the_c_headers() {
        macro_rules! check {
            ($name:ident, $size:expr, $($field:ident = $offset:expr),*) => {
                assert_eq!(size_of::<$name>(), $size, stringify!($name));
                $(assert_eq!(offset_of!($name, $field), $offset,
                    concat!(stringify!($name), ".", stringify!($field)));)*
            };
        }
        check!(InitializeOptions, 72, allocate = 8, release = 24, product_name = 32,
            product_version = 40, reserved = 48, system_options = 56, thread_affinity = 64);
        check!(PlatformOptions, 144, reserved = 8, product_id = 16, sandbox_id = 24,
            client_id = 32, client_secret = 40, is_server = 48, encryption_key = 56, country = 64,
            locale = 72, deployment_id = 80, flags = 88, cache_directory = 96,
            tick_budget_ms = 104, rtc_options = 112, integrated_platforms = 120,
            system_options = 128, network_timeout = 136);
        check!(LogMessage, 24, message = 8, level = 16);
        check!(Credentials, 24, token = 8, kind = 16);
        check!(UserLoginInfo, 24, display_name = 8, nsa_id_token = 16);
        check!(LoginOptions, 24, credentials = 8, user = 16);
        check!(LoginInfo, 32, client_data = 8, user = 16, continuance = 24);
        check!(CreateUserOptions, 16, continuance = 8);
        check!(CreateUserInfo, 24, client_data = 8, user = 16);
        check!(CreateDeviceIdOptions, 16, device_model = 8);
        check!(AuthExpirationInfo, 16, client_data = 0, user = 8);
        check!(NoOptions, 4, api_version = 0);
        check!(DoneInfo, 16, client_data = 8);
        check!(CreateLobbyOptions, 96, user = 8, max_members = 16, permission = 20,
            presence = 24, allow_invites = 28, bucket = 32, disable_host_migration = 40,
            enable_rtc_room = 44, rtc_options = 48, lobby_id = 56, enable_join_by_id = 64,
            rejoin_needs_invite = 68, platforms = 72, platform_count = 80,
            crossplay_opt_out = 84, rtc_join_action = 88);
        check!(UserLobbyOptions, 24, user = 8, lobby_id = 16);
        check!(LobbyInfo, 24, client_data = 8, lobby_id = 16);
        check!(JoinLobbyOptions, 48, details = 8, user = 16, presence = 24, rtc_options = 32,
            crossplay_opt_out = 40, rtc_join_action = 44);
        check!(MemberStatusInfo, 32, client_data = 0, lobby_id = 8, user = 16, status = 24);
        check!(NumberOptions, 8, number = 4);
        check!(SetLobbyIdOptions, 16, lobby_id = 8);
        check!(FindOptions, 16, user = 8);
        check!(SocketId, 40, name = 4);
        check!(SendPacketOptions, 64, user = 8, remote = 16, socket = 24, channel = 32,
            length = 36, data = 40, allow_delayed = 48, reliability = 52,
            disable_auto_accept = 56);
        check!(ReceivePacketOptions, 32, user = 8, max_length = 16, channel = 24);
        check!(SocketOptions, 24, user = 8, socket = 16);
        check!(ConnectionOptions, 32, user = 8, remote = 16, socket = 24);
        check!(ConnectionRequestInfo, 32, user = 8, remote = 16, socket = 24);
        check!(ConnectionClosedInfo, 40, user = 8, remote = 16, socket = 24, reason = 32);
    }

    #[test]
    fn socket_names_are_compared_up_to_their_end() {
        let mut received = SocketId::new("room-K7M3Q");
        received.name[20] = b'x';
        assert!(received.is(&SocketId::new("room-K7M3Q")));
        assert!(!received.is(&SocketId::new("room-K7M3")));
    }
}
