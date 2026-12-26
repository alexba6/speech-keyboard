//! Vérifie que le texte copié est servi sous chaque format texte annoncé.
//!
//! Un client peut demander n'importe quel nom annoncé dans `TARGETS` : s'il est
//! refusé, la copie réussit et le collage échoue. Voir `vendor/README.md`.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use arboard::{Clipboard, LinuxClipboardKind, SetExtLinux};
use x11rb::{
    connection::Connection,
    protocol::{
        xproto::{AtomEnum, ConnectionExt, CreateWindowAux, WindowClass},
        Event,
    },
    COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE,
};

const TEXT: &str = "bonjour été";

/// Demande la sélection SECONDARY au format `target` depuis un autre client
/// X11. `None` si le propriétaire refuse.
fn request_secondary(target: &str) -> Option<Vec<u8>> {
    let (conn, screen) = x11rb::connect(None).unwrap();
    let root = conn.setup().roots[screen].root;
    let window = conn.generate_id().unwrap();
    conn.create_window(
        COPY_DEPTH_FROM_PARENT,
        window,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )
    .unwrap();
    let atom = |name: &str| {
        conn.intern_atom(false, name.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    };
    let property = atom("WF_TEST_TARGET");
    conn.convert_selection(
        window,
        atom("SECONDARY"),
        atom(target),
        property,
        CURRENT_TIME,
    )
    .unwrap();
    conn.flush().unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match conn.poll_for_event().unwrap() {
            Some(Event::SelectionNotify(event)) if event.property == NONE => return None,
            Some(Event::SelectionNotify(_)) => {
                let reply = conn
                    .get_property(true, window, property, AtomEnum::ANY, 0, u32::MAX / 4)
                    .unwrap()
                    .reply()
                    .unwrap();
                return Some(reply.value);
            }
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("pas de réponse à la demande de `{target}`");
}

/// Passe par SECONDARY pour ne pas écraser le presse-papier de l'utilisateur.
#[test]
#[ignore = "nécessite un serveur X"]
fn every_advertised_text_target_is_served() {
    let mut clipboard = Clipboard::new().unwrap();
    clipboard
        .set()
        .clipboard(LinuxClipboardKind::Secondary)
        .text(TEXT)
        .unwrap();

    for target in [
        "UTF8_STRING",
        "text/plain;charset=utf-8",
        "text/plain;charset=UTF-8",
    ] {
        assert_eq!(
            request_secondary(target).as_deref(),
            Some(TEXT.as_bytes()),
            "texte non servi au format `{target}`"
        );
    }
}
