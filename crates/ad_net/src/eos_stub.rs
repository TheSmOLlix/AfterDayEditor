//! Non-Windows stub for Epic Online Services so the engine compiles and runs local rooms on Linux/macOS.

use std::path::{Path, PathBuf};

use crate::transport::{Delivery, Failure, PeerId, Transport, TransportEvent};

#[derive(Debug, Clone)]
pub struct OnlineKeys {
    pub product_id: String,
    pub sandbox_id: String,
    pub deployment_id: String,
    pub client_id: String,
    pub client_secret: String,
}

impl OnlineKeys {
    pub fn of_project(_project: &Path) -> Result<Option<Self>, String> {
        Ok(None)
    }
}

pub fn find_library(_project: &Path) -> Option<PathBuf> {
    None
}

pub fn shut_down() {}

pub struct Online;

impl Online {
    pub fn start(_keys: &OnlineKeys, _library: &Path, _name: &str) -> Result<Self, String> {
        Err("Epic Online Services is only enabled on Windows builds".into())
    }

    pub fn tick(&self) {}

    pub fn host(&self, _seats: u32) -> StubTransport {
        StubTransport { failed: false }
    }

    pub fn join(&self, _code: &str) -> StubTransport {
        StubTransport { failed: false }
    }
}

pub struct StubTransport {
    failed: bool,
}

impl Transport for StubTransport {
    fn poll(&mut self) -> Vec<TransportEvent> {
        if self.failed {
            Vec::new()
        } else {
            self.failed = true;
            vec![TransportEvent::Failed(Failure::Unreachable(
                "EOS is unavailable on this platform".into(),
            ))]
        }
    }

    fn send(&mut self, _to: PeerId, _data: &[u8], _delivery: Delivery) {}

    fn disconnect(&mut self, _peer: PeerId) {}

    fn room_code(&self) -> Option<String> {
        None
    }
}
