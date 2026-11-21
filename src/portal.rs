use std::{
    os::fd::{AsRawFd, OwnedFd},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use ashpd::desktop::{
    PersistMode, Session,
    screencast::{CursorMode, Screencast, SourceType},
};
use futures_lite::future::{block_on, race};

use crate::capture::Mode;

pub struct PortalCapture {
    session: Session<'static, Screencast<'static>>,
    fd: Option<OwnedFd>,
    node: u32,
}

impl PortalCapture {
    pub fn start(mode: Mode, stop: &AtomicBool) -> Result<Self> {
        block_on(async {
            let portal = Screencast::new()
                .await
                .context("Open the Wayland ScreenCast portal")?;
            let source = if mode == Mode::Extend {
                SourceType::Virtual
            } else {
                SourceType::Monitor
            };
            let sources = portal.available_source_types().await?;
            ensure!(
                sources.contains(source),
                "This compositor cannot provide that display mode."
            );
            let cursor = if portal
                .available_cursor_modes()
                .await
                .is_ok_and(|modes| modes.contains(CursorMode::Embedded))
            {
                CursorMode::Embedded
            } else {
                CursorMode::Hidden
            };
            let mut capture = Self {
                session: portal.create_session().await?,
                fd: None,
                node: 0,
            };
            race(
                async {
                    portal
                        .select_sources(
                            &capture.session,
                            cursor,
                            source.into(),
                            false,
                            None,
                            PersistMode::DoNot,
                        )
                        .await?
                        .response()?;
                    let response = portal.start(&capture.session, None).await?.response()?;
                    capture.node = response
                        .streams()
                        .first()
                        .context("No display was shared through the Wayland portal")?
                        .pipe_wire_node_id();
                    capture.fd = Some(portal.open_pipe_wire_remote(&capture.session).await?);
                    Ok(())
                },
                async {
                    while !stop.load(Ordering::Relaxed) {
                        async_io::Timer::after(Duration::from_millis(100)).await;
                    }
                    bail!("Display setup cancelled.")
                },
            )
            .await
            .context("Select the display in the Wayland sharing dialog")?;
            Ok(capture)
        })
    }

    pub fn source(&self) -> String {
        format!(
            "pipewiresrc fd={} path={} keepalive-time=250",
            self.fd.as_ref().expect("open PipeWire remote").as_raw_fd(),
            self.node
        )
    }
}

impl Drop for PortalCapture {
    fn drop(&mut self) {
        block_on(race(
            async {
                let _ = self.session.close().await;
            },
            async {
                async_io::Timer::after(Duration::from_millis(700)).await;
            },
        ));
    }
}
