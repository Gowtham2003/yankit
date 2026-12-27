//! Press keys in the focused window, by Linux key code: `press 42+110 28`, or
//! `press 28@500` to hold them for 500 ms.
//! For trying things in a nested compositor; mind which window has the focus.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut keyboard = yankit_wayland::Keyboard::connect()?;
    for chord in std::env::args().skip(1) {
        let (chord, ms) = chord.split_once('@').unwrap_or((&chord, "2"));
        let keys = chord.split('+').map(str::parse).collect::<Result<Vec<u32>, _>>()?;
        keyboard.hold(&keys, std::time::Duration::from_millis(ms.parse()?))?;
    }
    Ok(())
}
