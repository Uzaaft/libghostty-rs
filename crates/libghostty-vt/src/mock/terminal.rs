//! Minimal `ghostty_terminal_*` C boundary for Miri (used by `terminal::unit_tests`
//! and `effect::unit_tests`).

use std::ffi::c_void;
use std::mem::MaybeUninit;

use crate::ffi;

struct MockTerminal {
    userdata: *mut c_void,
    write: ffi::TerminalWritePtyFn,
    read: ffi::TerminalClipboardReadFn,
    resize: ffi::TerminalResizeWindowFn,
    unknown: ffi::TerminalUnknownSequenceFn,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ghostty_terminal_new(
    alloc: *const ffi::Allocator,
    out: *mut ffi::Terminal,
    _: u16,
    _: u16,
) -> ffi::Result::Type {
    assert!(alloc.is_null(), "mock only supports default allocator");
    let terminal = Box::new(MockTerminal {
        userdata: std::ptr::null_mut(),
        write: None,
        read: None,
        resize: None,
        unknown: None,
    });
    // SAFETY: Caller supplies a writable out parameter.
    unsafe { *out = Box::into_raw(terminal).cast() };
    ffi::Result::SUCCESS
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ghostty_terminal_free(terminal: ffi::Terminal) {
    // SAFETY: Handle came from `ghostty_terminal_new` and is freed once.
    unsafe { drop(Box::from_raw(terminal.cast::<MockTerminal>())) };
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ghostty_terminal_set(
    terminal: ffi::Terminal,
    option: ffi::TerminalOption::Type,
    value: *const c_void,
) -> ffi::Result::Type {
    // SAFETY: Live handle with exclusive access during registration.
    let terminal = unsafe { &mut *terminal.cast::<MockTerminal>() };
    match option {
        ffi::TerminalOption::USERDATA => terminal.userdata = value.cast_mut(),
        // SAFETY: Wrapper passes the matching callback ABI for each option.
        ffi::TerminalOption::WRITE_PTY => {
            terminal.write = unsafe { std::mem::transmute(value) };
        }
        ffi::TerminalOption::CLIPBOARD_READ => {
            terminal.read = unsafe { std::mem::transmute(value) };
        }
        ffi::TerminalOption::RESIZE_WINDOW => {
            terminal.resize = unsafe { std::mem::transmute(value) };
        }
        ffi::TerminalOption::UNKNOWN_SEQUENCE => {
            terminal.unknown = unsafe { std::mem::transmute(value) };
        }
        // `unregister_effects` clears every callback option on re-registration.
        ffi::TerminalOption::BELL
        | ffi::TerminalOption::CLIPBOARD_WRITE
        | ffi::TerminalOption::COLOR_SCHEME
        | ffi::TerminalOption::DESKTOP_NOTIFICATION
        | ffi::TerminalOption::DEVICE_ATTRIBUTES
        | ffi::TerminalOption::ENQUIRY
        | ffi::TerminalOption::PROGRAM_STATUS
        | ffi::TerminalOption::PROGRESS_REPORT
        | ffi::TerminalOption::PWD_CHANGED
        | ffi::TerminalOption::RENDER_HOLD
        | ffi::TerminalOption::RESET
        | ffi::TerminalOption::SEMANTIC_PROMPT
        | ffi::TerminalOption::SIZE
        | ffi::TerminalOption::TITLE_CHANGED
        | ffi::TerminalOption::XTVERSION
            if value.is_null() => {}
        _ => panic!("unexpected option in Miri mock: {option}"),
    }
    ffi::Result::SUCCESS
}

unsafe extern "C" fn reply_to_read(
    read: *const ffi::ClipboardRead,
    reply: *const ffi::ClipboardReadReply,
) {
    // SAFETY: `reply` and its buffers are valid for the duration of this call;
    // read every slice so Miri checks for dangling/uninit reply buffers.
    unsafe {
        let reply = &*reply;
        if reply.contents_len > 0 {
            for content in std::slice::from_raw_parts(reply.contents, reply.contents_len) {
                let _ = (content.mime.to_bytes(), content.data.to_bytes());
            }
        }
        if reply.available_len > 0 {
            for mime in std::slice::from_raw_parts(reply.available, reply.available_len) {
                let _ = mime.to_bytes();
            }
        }
        let terminal = (*read).ctx.cast_mut().cast::<ffi::TerminalImpl>();
        let mock = &*terminal.cast::<MockTerminal>();
        let (userdata, write) = (mock.userdata, mock.write.unwrap());
        let bytes = b"\x1b]52;c;\x1b\\";
        write(terminal, userdata, bytes.as_ptr(), bytes.len());
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ghostty_terminal_vt_write(
    terminal: ffi::Terminal,
    data: *const u8,
    len: usize,
) {
    // Copy callbacks out so no borrow of `MockTerminal` spans dispatch.
    let (userdata, write, read, resize, unknown) = {
        // SAFETY: Wrapper passes a live mock handle.
        let mock = unsafe { &*terminal.cast::<MockTerminal>() };
        (
            mock.userdata,
            mock.write,
            mock.read,
            mock.resize,
            mock.unknown,
        )
    };
    // SAFETY: Wrapper passes an initialized byte slice.
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    if let Some(kind) = bytes.strip_prefix(b"resize:") {
        // Leave inactive union bytes uninit so Miri catches invalid reads.
        let mut request = MaybeUninit::<ffi::TerminalResizeWindow>::uninit();
        let p = request.as_mut_ptr();
        // SAFETY: `p` is writable and aligned; `&raw mut` avoids reading uninit.
        unsafe {
            if kind == b"grid" {
                (&raw mut (*p).tag).write(ffi::TerminalResizeWindowTag::GRID);
                (&raw mut (*p).value.grid).write(ffi::TerminalResizeWindowGrid {
                    rows: 30,
                    columns: 100,
                });
            } else {
                (&raw mut (*p).tag).write(ffi::TerminalResizeWindowTag::GRID + 1);
            }
            resize.unwrap()(terminal, userdata, p.cast_const());
        }
    } else if let Some(kind) = bytes.strip_prefix(b"unknown:") {
        let content = ffi::String::from(&b"payload"[..]);
        let mut sequence = MaybeUninit::<ffi::TerminalUnknownSequence>::uninit();
        let p = sequence.as_mut_ptr();
        // SAFETY: `p` is writable and aligned; `content` outlives the call.
        unsafe {
            match kind {
                b"apc" => {
                    (&raw mut (*p).tag).write(ffi::TerminalUnknownSequenceTag::APC);
                    (&raw mut (*p).value.apc).write(ffi::TerminalUnknownStringSequence {
                        truncated: true,
                        content,
                    });
                }
                b"osc" | b"osc-badterm" => {
                    let terminator = if kind == b"osc" {
                        ffi::OscTerminator::BEL
                    } else {
                        ffi::OscTerminator::BEL + 1
                    };
                    (&raw mut (*p).tag).write(ffi::TerminalUnknownSequenceTag::OSC);
                    (&raw mut (*p).value.osc).write(ffi::TerminalUnknownOscSequence {
                        truncated: false,
                        content,
                        terminator,
                    });
                }
                _ => (&raw mut (*p).tag).write(ffi::TerminalUnknownSequenceTag::OSC + 1),
            }
            unknown.unwrap()(terminal, userdata, p.cast_const());
        }
    } else if bytes == b"\x1b]52;c;?\x1b\\" {
        let request = ffi::ClipboardRead {
            ctx: terminal.cast(),
            reply: Some(reply_to_read),
            ..ffi::ClipboardRead::default()
        };
        // SAFETY: `request` outlives synchronous dispatch.
        unsafe { read.unwrap()(terminal, userdata, &raw const request) };
    } else if bytes == b"\x1b[5n" {
        let bytes = b"\x1b[0n";
        // SAFETY: Registered callback and userdata.
        unsafe { write.unwrap()(terminal, userdata, bytes.as_ptr(), bytes.len()) };
    } else {
        panic!("unexpected input in Miri mock");
    }
}
