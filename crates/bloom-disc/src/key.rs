//! Remote-control keys accepted by `bd_user_input` (see `keys.h`).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// Numeric key 0..=9.
    Digit(u8),
    RootMenu,
    Popup,
    Up,
    Down,
    Left,
    Right,
    Enter,
    /// Mouse click; translated to Enter if the pointer is over a button.
    MouseActivate,
    Red,
    Green,
    Yellow,
    Blue,
}

impl Key {
    /// Raw `bd_vk_key_e` value. Bloom sends "typed" keys (no press/release
    /// flags), which both HDMV and BD-J menus accept.
    pub(crate) fn raw(self) -> u32 {
        match self {
            Key::Digit(d) => u32::from(d.min(9)),
            Key::RootMenu => 10,
            Key::Popup => 11,
            Key::Up => 12,
            Key::Down => 13,
            Key::Left => 14,
            Key::Right => 15,
            Key::Enter => 16,
            Key::MouseActivate => 17,
            Key::Red => 403,
            Key::Green => 404,
            Key::Yellow => 405,
            Key::Blue => 406,
        }
    }
}
