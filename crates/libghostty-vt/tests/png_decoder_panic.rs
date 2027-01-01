//! A program can send any PNG through the pty, and decoders may panic on
//! malformed ones. libghostty calls the decoder from an `extern "C"`
//! callback, where an unwinding panic aborts the host, so the panic must be
//! caught and the image rejected. The decoder hook is process-global, so
//! this lives in its own test binary.
// These call into libghostty, which Miri cannot execute.
#![cfg(all(feature = "kitty-graphics", feature = "png", not(miri)))]

use libghostty_vt::{Terminal, TerminalView, effect, sys};

/// Transmit a base64-encoded PNG as image 1 and return the terminal's reply.
fn transmit_png(base64: &str) -> String {
    struct Handler {
        output: Vec<u8>,
    }
    impl effect::OnPtyWrite for Handler {
        fn on_pty_write<'t>(&mut self, _terminal: &'t TerminalView<'_>, data: &'t [u8]) {
            self.output.extend_from_slice(data);
        }
    }

    let mut terminal = Terminal::new(80, 24).unwrap();
    terminal.resize(80, 24, 8, 16).unwrap();
    terminal
        .set_kitty_image_storage_limit(Some(64 * 1024 * 1024))
        .unwrap();
    terminal
        .register_effects(Handler { output: vec![] })
        .unwrap()
        .with_on_pty_write()
        .unwrap();
    terminal.vt_write(format!("\x1b_Ga=t,f=100,i=1;{base64}\x1b\\").as_bytes());
    let handler = terminal.effect_handler_mut::<Handler>().unwrap();
    String::from_utf8_lossy(&handler.output).into_owned()
}

#[test]
fn panicking_decoder_rejects_the_image_instead_of_aborting() {
    sys::PNG_DECODER
        .install_with(|| Box::leak(Box::new(sys::RustPngDecoder::new())))
        .unwrap();

    // A 1x1 indexed PNG whose PLTE chunk is 4 bytes long. The PNG spec
    // (11.2.3) makes a length not divisible by 3 an error; png 0.18.1
    // accepts the chunk and then panics while expanding the palette.
    // Before the fix this aborted the test binary.
    let reply = transmit_png(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABAQMAAAAl21bKAAAABFBMVEUAAAAAtKOuegAA\
         AA1JREFUeAEBAgD9/wAAAAIAAX4FDdIAAAAASUVORK5CYII=",
    );
    assert!(reply.contains("i=1;"), "no reply: {reply:?}");
    assert!(
        !reply.contains(";OK"),
        "malformed image was accepted: {reply:?}"
    );

    // The decoder stays installed and still decodes a valid 1x1 PNG.
    let reply = transmit_png(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAA\
         DUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==",
    );
    assert!(reply.contains(";OK"), "valid image was rejected: {reply:?}");
}
