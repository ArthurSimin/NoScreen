use anyhow::Result;
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{
            Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, PropMode, Window,
            WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

pub(super) struct FullscreenWindow {
    connection: RustConnection,
    id: Window,
    wm_delete: Atom,
}

impl FullscreenWindow {
    pub(super) fn open() -> Result<Self> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = &connection.setup().roots[screen];
        let id = connection.generate_id()?;
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                root.root,
                0,
                0,
                root.width_in_pixels,
                root.height_in_pixels,
                0,
                WindowClass::INPUT_OUTPUT,
                root.root_visual,
                &CreateWindowAux::new()
                    .background_pixel(root.black_pixel)
                    .event_mask(EventMask::STRUCTURE_NOTIFY),
            )?
            .check()?;
        let atom = |name: &[u8]| -> Result<Atom> {
            Ok(connection.intern_atom(false, name)?.reply()?.atom)
        };
        let wm_protocols = atom(b"WM_PROTOCOLS")?;
        let wm_delete = atom(b"WM_DELETE_WINDOW")?;
        let wm_state = atom(b"_NET_WM_STATE")?;
        let fullscreen = atom(b"_NET_WM_STATE_FULLSCREEN")?;
        connection
            .change_property32(
                PropMode::REPLACE,
                id,
                wm_protocols,
                AtomEnum::ATOM,
                &[wm_delete],
            )?
            .check()?;
        connection
            .change_property32(
                PropMode::REPLACE,
                id,
                wm_state,
                AtomEnum::ATOM,
                &[fullscreen],
            )?
            .check()?;
        connection
            .change_property8(
                PropMode::REPLACE,
                id,
                AtomEnum::WM_NAME,
                AtomEnum::STRING,
                b"NoScreen remote display",
            )?
            .check()?;
        connection
            .change_property8(
                PropMode::REPLACE,
                id,
                AtomEnum::WM_CLASS,
                AtomEnum::STRING,
                b"noscreen-display\0NoScreen\0",
            )?
            .check()?;
        connection.map_window(id)?.check()?;
        connection.flush()?;
        Ok(Self {
            connection,
            id,
            wm_delete,
        })
    }

    pub(super) fn handle(&self) -> usize {
        self.id as usize
    }

    pub(super) fn closed(&self) -> Result<bool> {
        while let Some(event) = self.connection.poll_for_event()? {
            match event {
                Event::ClientMessage(message)
                    if message.window == self.id
                        && message.data.as_data32()[0] == self.wm_delete =>
                {
                    return Ok(true);
                }
                Event::DestroyNotify(event) if event.window == self.id => return Ok(true),
                _ => {}
            }
        }
        Ok(false)
    }
}

impl Drop for FullscreenWindow {
    fn drop(&mut self) {
        let _ = self.connection.destroy_window(self.id);
        let _ = self.connection.flush();
    }
}
