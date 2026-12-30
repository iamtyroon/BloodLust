//! A window that somebody has to see now.

/// Puts the windows of this program that have `title` above all others, as soon as they are there.
///
/// Windows lets no program take the front from the one that a person works with: a window that asks
/// for it only blinks in the taskbar, and opens behind the browser that has just sent a link. This
/// leaves the keyboard where it is. On other systems the window manager decides.
pub fn to_the_top(title: &'static str) {
    #[cfg(windows)]
    let _ = std::thread::Builder::new()
        .name("front".into())
        .stack_size(256 * 1024)
        .spawn(move || windows::raise(title));
    #[cfg(not(windows))]
    let _ = title;
}

#[cfg(windows)]
mod windows {
    use std::ptr::null_mut;
    use std::thread::sleep;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic,
        IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };

    /// How Rune calls its windows.
    const CLASS: &str = "RuneWindow";
    /// A window that comes back from the tray needs a moment.
    const LOOK: Duration = Duration::from_millis(100);
    const TRIES: usize = 30;
    const MOST: usize = 16;

    pub(super) fn raise(title: &str) {
        for _ in 0..TRIES {
            sleep(LOOK);
            let seen = own(title);
            for &window in &seen {
                lift(window);
            }
            if !seen.is_empty() {
                return;
            }
        }
    }

    /// The windows of this program with this title that can be seen.
    #[expect(unsafe_code, reason = "std knows no windows")]
    fn own(title: &str) -> Vec<HWND> {
        let [class, title] = [CLASS, title].map(|text| {
            let end = std::iter::once(0);
            text.encode_utf16().chain(end).collect::<Vec<u16>>()
        });
        let mut seen = Vec::new();
        let mut last = null_mut();
        // They may change their order meanwhile, and nobody should go round for ever.
        for _ in 0..MOST {
            // SAFETY: both texts end with a zero and outlive the call.
            last = unsafe { FindWindowExW(null_mut(), last, class.as_ptr(), title.as_ptr()) };
            if last.is_null() {
                break;
            }
            let mut process = 0;
            // SAFETY: a window that is gone by now is an answer, too, and `process` is ours.
            let shown = unsafe {
                GetWindowThreadProcessId(last, &raw mut process);
                process == GetCurrentProcessId()
                    && IsWindowVisible(last) != 0
                    && IsIconic(last) == 0
            };
            if shown {
                seen.push(last);
            }
        }
        seen
    }

    /// Above all others for a moment, and then the first among them.
    #[expect(unsafe_code, reason = "std knows no windows")]
    fn lift(window: HWND) {
        for place in [HWND_TOPMOST, HWND_NOTOPMOST] {
            // SAFETY: the call takes plain values, and refuses a window that is gone.
            unsafe {
                SetWindowPos(
                    window,
                    place,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}
