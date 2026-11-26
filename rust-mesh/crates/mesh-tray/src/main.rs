//! `mesh-tray.exe` : icône de notification Windows pour piloter le démon via IPC.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("mesh-tray ne fonctionne que sous Windows.");
}

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(windows)]
mod win {
    use mesh_ipc::{Request, Response};
    use std::sync::mpsc;
    use std::time::Duration;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIconBuilder};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MSG, MessageBoxW, PM_REMOVE,
        PeekMessageW, TranslateMessage,
    };

    const CF_UNICODETEXT: u32 = 13;

    #[derive(Clone, Copy, PartialEq)]
    enum Color {
        Green,
        Grey,
        Orange,
        Red,
    }

    #[derive(Clone)]
    struct Snapshot {
        color: Color,
        /// "running" | "stopped" | "starting" | "needs-join" | "error" | "unreachable"
        state: String,
        text: String,
        ip: Option<String>,
    }

    fn icon(color: Color) -> Icon {
        let (r, g, b) = match color {
            Color::Green => (46u8, 180, 80),
            Color::Grey => (140, 140, 140),
            Color::Orange => (240, 150, 30),
            Color::Red => (220, 50, 47),
        };
        const N: u32 = 32;
        let mut px = Vec::with_capacity((N * N * 4) as usize);
        let c = (N as f32 - 1.0) / 2.0;
        let rad = 14.0f32;
        for y in 0..N {
            for x in 0..N {
                let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
                let a = (rad + 0.5 - d).clamp(0.0, 1.0);
                px.extend_from_slice(&[r, g, b, (a * 255.0) as u8]);
            }
        }
        Icon::from_rgba(px, N, N).expect("icône RGBA valide")
    }

    fn poll() -> Snapshot {
        let unreachable = |why: String| Snapshot {
            color: Color::Grey,
            state: "unreachable".into(),
            text: format!("Service arrêté{why}"),
            ip: None,
        };
        let resp = match mesh_ipc::call_blocking(&mesh_ipc::default_endpoint(), &Request::Status) {
            Ok(r) => r,
            Err(_) => return unreachable(String::new()),
        };
        let Some(st) = resp.status else {
            return unreachable(String::new());
        };
        let ip = st.mesh.as_ref().and_then(|m| m.mesh_ip).map(|i| i.to_string());
        let peers = st.mesh.as_ref().map(|m| m.peers.len()).unwrap_or(0);
        let err = st.error.clone().unwrap_or_default();
        let (color, text) = match st.state.as_str() {
            "running" => (
                Color::Green,
                format!("Connecté — {} — {} pair(s)", ip.as_deref().unwrap_or("?"), peers),
            ),
            "stopped" => (Color::Grey, "Déconnecté".to_string()),
            "starting" => (Color::Orange, "Connexion en cours…".to_string()),
            "needs-join" => (Color::Orange, "Aucun réseau — rejoindre une invitation".to_string()),
            "joining" => (Color::Orange, "Adhésion en cours (authentification ?) — voir `mesh status`".to_string()),
            "error" => (Color::Red, format!("Erreur : {err}")),
            other => (Color::Grey, other.to_string()),
        };
        Snapshot { color, state: st.state, text, ip }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn message_box(title: &str, text: &str, error: bool) {
        let (t, m) = (wide(title), wide(text));
        let flags = MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION };
        // SAFETY: chaînes UTF-16 terminées par NUL valides pendant l'appel.
        unsafe { MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), flags) };
    }

    fn clipboard_get() -> Option<String> {
        // SAFETY: séquence Open/Get/Lock/Unlock/Close standard ; pointeurs vérifiés non nuls.
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let mut out = None;
            let h: HANDLE = GetClipboardData(CF_UNICODETEXT);
            if !h.is_null() {
                let p = GlobalLock(h) as *const u16;
                if !p.is_null() {
                    let mut len = 0;
                    while *p.add(len) != 0 && len < 65536 {
                        len += 1;
                    }
                    out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)));
                    GlobalUnlock(h);
                }
            }
            CloseClipboard();
            out
        }
    }

    fn clipboard_set(text: &str) {
        let w = wide(text);
        let bytes = w.len() * 2;
        // SAFETY: le bloc alloué fait `bytes` octets ; la propriété passe au presse-papiers
        // si SetClipboardData réussit.
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return;
            }
            EmptyClipboard();
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if !h.is_null() {
                let p = GlobalLock(h) as *mut u16;
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                    GlobalUnlock(h);
                    SetClipboardData(CF_UNICODETEXT, h);
                }
            }
            CloseClipboard();
        }
    }

    /// Exécute une requête IPC hors du fil UI, signale les erreurs, puis rafraîchit l'état.
    fn spawn_action(tx: mpsc::Sender<Snapshot>, req: Request, ok_msg: Option<&'static str>) {
        std::thread::spawn(move || {
            let res: Result<Response, _> = mesh_ipc::call_blocking(&mesh_ipc::default_endpoint(), &req);
            match res {
                Ok(r) if r.ok => {
                    if let Some(m) = ok_msg {
                        message_box("Rust Mesh", m, false);
                    }
                }
                Ok(r) => message_box(
                    "Rust Mesh",
                    &format!("Échec : {}", r.error.unwrap_or_else(|| "erreur inconnue".into())),
                    true,
                ),
                Err(e) => message_box(
                    "Rust Mesh",
                    &format!("Service injoignable : {e:#}"),
                    true,
                ),
            }
            let _ = tx.send(poll());
        });
    }

    pub fn run() {
        let (tx, rx) = mpsc::channel::<Snapshot>();

        let m_status = MenuItem::new("Démarrage…", false, None);
        let m_up = MenuItem::new("Connecter", false, None);
        let m_down = MenuItem::new("Déconnecter", false, None);
        let m_join = MenuItem::new("Rejoindre un réseau…", true, None);
        let m_copy = MenuItem::new("Copier mon IP", false, None);
        let m_quit = MenuItem::new("Quitter", true, None);
        let menu = Menu::new();
        let _ = menu.append_items(&[
            &m_status,
            &PredefinedMenuItem::separator(),
            &m_up,
            &m_down,
            &m_join,
            &m_copy,
            &PredefinedMenuItem::separator(),
            &m_quit,
        ]);

        let tray = match TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Rust Mesh")
            .with_icon(icon(Color::Grey))
            .build()
        {
            Ok(t) => t,
            Err(e) => {
                message_box("Rust Mesh", &format!("Impossible de créer l'icône : {e}"), true);
                return;
            }
        };

        // Fil de sondage : état toutes les 3 s.
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                loop {
                    if tx.send(poll()).is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(3));
                }
            });
        }

        let mut current = Snapshot { color: Color::Grey, state: String::new(), text: String::new(), ip: None };
        let mut shown_color: Option<Color> = None;
        let mut quit = false;

        while !quit {
            // Messages Win32 (nécessaires au fonctionnement de l'icône et du menu).
            // SAFETY: boucle de messages standard sur le fil qui a créé la fenêtre cachée.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            while let Ok(ev) = MenuEvent::receiver().try_recv() {
                if ev.id == *m_quit.id() {
                    quit = true;
                } else if ev.id == *m_up.id() {
                    spawn_action(tx.clone(), Request::Up, None);
                } else if ev.id == *m_down.id() {
                    spawn_action(tx.clone(), Request::Down, None);
                } else if ev.id == *m_copy.id() {
                    if let Some(ip) = &current.ip {
                        clipboard_set(ip);
                    }
                } else if ev.id == *m_join.id() {
                    let token = clipboard_get().map(|s| s.trim().to_string()).unwrap_or_default();
                    if token.starts_with("rminv1.") {
                        spawn_action(
                            tx.clone(),
                            Request::Join { invite: token, name: None, replace: false },
                            Some("Réseau rejoint."),
                        );
                    } else {
                        message_box(
                            "Rust Mesh",
                            "Le presse-papiers ne contient pas d'invitation (rminv1.…).\nCopiez le jeton d'invitation puis réessayez.",
                            true,
                        );
                    }
                }
            }

            while let Ok(s) = rx.try_recv() {
                m_status.set_text(&s.text);
                m_up.set_enabled(s.state == "stopped");
                m_down.set_enabled(s.state == "running" || s.state == "starting");
                m_copy.set_enabled(s.ip.is_some());
                m_join.set_enabled(s.state == "needs-join" || s.state == "stopped" || s.state == "running");
                let _ = tray.set_tooltip(Some(format!("Rust Mesh — {}", s.text)));
                if shown_color != Some(s.color) {
                    let _ = tray.set_icon(Some(icon(s.color)));
                    shown_color = Some(s.color);
                }
                current = s;
            }

            std::thread::sleep(Duration::from_millis(40));
        }
    }
}
