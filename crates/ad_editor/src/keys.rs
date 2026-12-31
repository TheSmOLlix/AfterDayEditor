use winit::keyboard::KeyCode;

pub fn keycode_name(code: KeyCode) -> Option<&'static str> {
    Some(match code {
        KeyCode::KeyW => "W",
        KeyCode::KeyA => "A",
        KeyCode::KeyS => "S",
        KeyCode::KeyD => "D",
        KeyCode::KeyQ => "Q",
        KeyCode::KeyE => "E",
        KeyCode::KeyR => "R",
        KeyCode::KeyB => "B",
        KeyCode::KeyF => "F",
        KeyCode::KeyG => "G",
        KeyCode::Tab => "TAB",
        KeyCode::Space => "SPACE",
        KeyCode::PageUp => "PAGEUP",
        KeyCode::ShiftLeft | KeyCode::ShiftRight => "SHIFT",
        KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::KeyC => "CTRL",
        _ => return None,
    })
}
