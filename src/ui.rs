mod nearby;

use std::{borrow::Cow, time::Duration};

use gpui::{
    App, Application, AssetSource, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle,
    KeyBinding, SharedString, Stateful, Window, WindowBounds, WindowDecorations, WindowOptions,
    actions, div, img, prelude::*, px, rgb, size,
};

use noscreen::{
    capture::{Mode, NATIVE, PROFILES, Profile, platform_name, supports_extension},
    host::{Event, Session, Stats, Transport},
    identity::Identity,
    wire::{Format, Pairing},
};

const BACKGROUND: u32 = 0x10121b;
const PANEL: u32 = 0x171a26;
const EDGE: u32 = 0x2c3244;
const TEXT: u32 = 0xf4f5fa;
const MUTED: u32 = 0xa9afc6;
const ACCENT: u32 = 0xa8bdff;
const SELECTED: u32 = 0x262e49;
const HOVER: u32 = 0x22283a;

actions!(noscreen_ui, [Next, Previous]);

pub fn open() {
    Application::new().with_assets(Assets).run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("tab", Next, None),
            KeyBinding::new("shift-tab", Previous, None),
        ]);
        let bounds = Bounds::centered(None, size(px(976.), px(642.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(800.), px(615.))),
                window_decorations: Some(WindowDecorations::Server),
                app_id: Some("io.noscreen.Host".into()),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("NoScreen");
                cx.new(|cx| Dashboard::new(window, cx))
            },
        )
        .expect("Open NoScreen window");
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let image: &[u8] = match path {
            "logo.png" => include_bytes!("../assets/logo.png"),
            "displays.png" => include_bytes!("../assets/displays.png"),
            "wifi.png" => include_bytes!("../assets/wifi.png"),
            "usb.png" => include_bytes!("../assets/usb.png"),
            "extend.png" => include_bytes!("../assets/extend.png"),
            "mirror.png" => include_bytes!("../assets/mirror.png"),
            "arrow.png" => include_bytes!("../assets/arrow.png"),
            "copy.png" => include_bytes!("../assets/copy.png"),
            "check.png" => include_bytes!("../assets/check.png"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(image)))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[derive(Clone, Copy)]
enum Status {
    Idle,
    Starting,
    Waiting,
    Connecting,
    Live(Format, &'static str),
    Stopping,
}

struct Dashboard {
    focus: FocusHandle,
    show_nearby: bool,
    nearby: Entity<nearby::ReceiverPanel>,
    allow_control: bool,
    transport: Transport,
    mode: Mode,
    profile: Profile,
    can_extend: bool,
    session: Option<Session>,
    status: Status,
    pairing: Option<Pairing>,
    stats: Stats,
    message: Option<String>,
    copied: bool,
}

impl Dashboard {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        let can_extend = supports_extension();
        Self {
            focus,
            show_nearby: false,
            nearby: cx.new(nearby::ReceiverPanel::new),
            allow_control: false,
            transport: Transport::Usb,
            mode: if can_extend {
                Mode::Extend
            } else {
                Mode::Mirror
            },
            profile: NATIVE,
            can_extend,
            session: None,
            status: Status::Idle,
            pairing: None,
            stats: Stats::default(),
            message: None,
            copied: false,
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            self.status = Status::Stopping;
            self.pairing = None;
            session.stop();
        } else {
            self.stats = Stats::default();
            self.message = None;
            self.copied = false;
            self.status = Status::Starting;
            self.session = Some(Session::start(
                self.transport,
                self.mode,
                self.profile,
                self.allow_control,
            ));
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    match this.update(cx, |view, cx| view.read_events(cx)) {
                        Ok(true) => {}
                        _ => break,
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn read_events(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        let events: Vec<_> = session.events.try_iter().collect();
        if events.is_empty() {
            return true;
        }
        for event in events {
            if matches!(self.status, Status::Stopping) && !matches!(event, Event::Ended(_)) {
                continue;
            }
            match event {
                Event::Ready(pairing) => {
                    self.nearby
                        .update(cx, |nearby, cx| nearby.exclude(pairing.fingerprint, cx));
                    self.pairing = (self.transport == Transport::Wifi).then_some(pairing);
                    self.status = Status::Waiting;
                }
                Event::Connecting => {
                    self.status = Status::Connecting;
                    self.pairing = None;
                }
                Event::Streaming(format, encoder) => self.status = Status::Live(format, encoder),
                Event::Stats(stats) => self.stats = stats,
                Event::Note(message) => self.message = Some(message),
                Event::Ended(error) => {
                    self.status = Status::Idle;
                    self.session = None;
                    self.pairing = None;
                    self.message = error;
                }
            }
        }
        cx.notify();
        self.session.is_some()
    }

    fn connection(&self, cx: &mut Context<Self>) -> Div {
        let enabled = self.session.is_none();
        col().gap_3().child(section_title("Connection")).children(
            [
                (
                    Transport::Wifi,
                    "wifi",
                    "Wi-Fi",
                    "Connect on the same local network",
                ),
                (
                    Transport::Usb,
                    "usb",
                    "USB cable",
                    "Connect an Android phone with USB debugging",
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (value, id, name, detail))| {
                let selected = self.transport == value;
                option(id, selected, enabled, index as isize + 1)
                    .flex()
                    .gap_3()
                    .items_center()
                    .w_full()
                    .h(px(62.))
                    .px_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size_9()
                            .rounded_lg()
                            .bg(rgb(if selected { 0x36436a } else { 0x242b40 }))
                            .child(icon(
                                if value == Transport::Wifi {
                                    "wifi.png"
                                } else {
                                    "usb.png"
                                },
                                21.,
                            )),
                    )
                    .child(
                        col()
                            .gap_0p5()
                            .flex_1()
                            .child(label(name, 14., TEXT).font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(label(detail, 12., MUTED)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(18.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(if selected { ACCENT } else { 0x545d76 }))
                            .when(selected, |el| {
                                el.child(div().size(px(8.)).rounded_full().bg(rgb(ACCENT)))
                            }),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.session.is_none() {
                            view.transport = value;
                            cx.notify();
                        }
                    }))
            }),
        )
    }

    fn display(&self, cx: &mut Context<Self>) -> Div {
        let enabled = self.session.is_none();
        col()
            .gap_3()
            .child(section_title("Display"))
            .child(
                div().flex().gap_2().children(
                    [
                        (Mode::Extend, "extend", "Extend", "extend.png"),
                        (Mode::Mirror, "mirror", "Mirror", "mirror.png"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (mode, id, name, asset))| {
                        let available = mode != Mode::Extend || self.can_extend;
                        option(
                            id,
                            self.mode == mode,
                            enabled && available,
                            index as isize + 3,
                        )
                        .flex()
                        .flex_1()
                        .h_10()
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .opacity(if available { 1.0 } else { 0.45 })
                        .child(icon(asset, 18.))
                        .child(label(name, 13., TEXT).font_weight(gpui::FontWeight::SEMIBOLD))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.session.is_none() && available {
                                view.mode = mode;
                                cx.notify();
                            }
                        }))
                    }),
                ),
            )
            .child(
                col()
                    .gap_2()
                    .child(label("Stream quality", 12., MUTED))
                    .child(
                        div().flex().gap_2().children(
                            [
                                (NATIVE, "native", "Auto"),
                                (PROFILES[0], "720p", "720p 30"),
                                (PROFILES[1], "1080p", "1080p 30"),
                                (PROFILES[2], "1080p60", "1080p 60"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(index, (profile, id, title))| {
                                option(id, self.profile == profile, enabled, index as isize + 5)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_1()
                                    .h_8()
                                    .px_1()
                                    .child(
                                        label(
                                            title,
                                            12.,
                                            if self.profile == profile {
                                                ACCENT
                                            } else {
                                                MUTED
                                            },
                                        )
                                        .font_weight(gpui::FontWeight::SEMIBOLD),
                                    )
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if view.session.is_none() {
                                            view.profile = profile;
                                            cx.notify();
                                        }
                                    }))
                            }),
                        ),
                    ),
            )
            .child(label(
                if !self.can_extend {
                    if cfg!(windows) {
                        "Enable a second output in Windows Display Settings."
                    } else {
                        "Extend needs a configured RandR output."
                    }
                } else if self.profile == NATIVE {
                    "Receiver aspect ratio · up to 60 fps"
                } else {
                    self.profile.label
                },
                12.,
                MUTED,
            ))
    }

    fn permissions(&self, cx: &mut Context<Self>) -> Div {
        let enabled = self.session.is_none();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                option("allow-control", self.allow_control, enabled, 9)
                    .flex()
                    .items_center()
                    .gap_2()
                    .h_8()
                    .px_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(17.))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(if self.allow_control { ACCENT } else { EDGE }))
                            .when(self.allow_control, |box_| {
                                box_.child(icon("check.png", 15.))
                            }),
                    )
                    .child(label("Allow remote control", 13., TEXT))
                    .on_click(cx.listener(|view, _, _, cx| {
                        if view.session.is_none() {
                            view.allow_control = !view.allow_control;
                            cx.notify();
                        }
                    })),
            )
            .when(self.transport == Transport::Wifi && enabled, |row| {
                row.child(
                    option("reset-pairing", false, true, 10)
                        .flex()
                        .items_center()
                        .h_8()
                        .px_2()
                        .child(label("Reset Wi-Fi pairing", 12., MUTED))
                        .on_click(cx.listener(|view, _, _, cx| {
                            if view.session.is_none() {
                                view.message = Some(match Identity::reset() {
                                    Ok(()) => "Saved Wi-Fi links have been revoked.".into(),
                                    Err(error) => format!("{error:#}"),
                                });
                                cx.notify();
                            }
                        })),
                )
            })
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let (title, detail, dot) = match self.status {
            Status::Idle if self.message.is_some() => {
                ("Ready", self.message.clone().unwrap_or_default(), 0xffa6ab)
            }
            Status::Idle => (
                "Ready",
                "Start a session to connect a screen.".into(),
                0x75809e,
            ),
            Status::Starting => ("Starting…", "Opening the connection.".into(), ACCENT),
            Status::Waiting if self.pairing.is_some() => (
                "Waiting for a device",
                "Paste the pairing link into NoScreen on Android.".into(),
                ACCENT,
            ),
            Status::Waiting => (
                "Waiting for USB",
                "Opening NoScreen on the phone.".into(),
                ACCENT,
            ),
            Status::Connecting => (
                "Starting the display…",
                "The receiver is connected.".into(),
                ACCENT,
            ),
            Status::Live(format, encoder) => (
                "Streaming",
                format!(
                    "{} × {} · {} / {} fps · {:.1} Mbps · {encoder}",
                    format.width,
                    format.height,
                    self.stats.fps,
                    format.fps,
                    f64::from(self.stats.kbps) / 1000.,
                ),
                0x74dbab,
            ),
            Status::Stopping => (
                "Stopping…",
                "Closing the display and connection.".into(),
                0x75809e,
            ),
        };
        let active = self.session.is_some();
        let stopping = matches!(self.status, Status::Stopping);
        div()
            .flex()
            .gap_3()
            .items_center()
            .w_full()
            .border_t_1()
            .border_color(rgb(EDGE))
            .pt_4()
            .child(
                div()
                    .flex()
                    .items_start()
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .child(div().mt_1p5().size(px(8.)).rounded_full().bg(rgb(dot)))
                    .child(
                        col()
                            .gap_1()
                            .min_w_0()
                            .child(label(title, 13., TEXT).font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(label(detail, 12., MUTED)),
                    ),
            )
            .when_some(self.pairing, |row, pairing| {
                row.child(
                    option("copy-link", false, true, 12)
                        .flex()
                        .items_center()
                        .h_10()
                        .gap_2()
                        .px_3()
                        .child(icon(
                            if self.copied { "check.png" } else { "copy.png" },
                            17.,
                        ))
                        .child(label(
                            if self.copied {
                                "Copied"
                            } else {
                                "Copy pairing link"
                            },
                            13.,
                            TEXT,
                        ))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(pairing.to_string()));
                            view.copied = true;
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id("session")
                    .tab_index(13)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(if active { EDGE } else { ACCENT }))
                    .bg(rgb(if active { PANEL } else { ACCENT }))
                    .h(px(42.))
                    .px_4()
                    .when(!stopping, |button| {
                        button
                            .cursor_pointer()
                            .hover(move |el| el.bg(rgb(if active { HOVER } else { 0xc7d4ff })))
                    })
                    .focus(|el| el.border_color(gpui::white()))
                    .child(
                        label(
                            if stopping {
                                "Stopping…"
                            } else if active {
                                "Stop session"
                            } else {
                                "Start session"
                            },
                            13.,
                            if active { TEXT } else { 0x182640 },
                        )
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .when(!active, |button| button.child(icon("arrow.png", 17.)))
                    .on_click(cx.listener(|view, _, _, cx| {
                        if !matches!(view.status, Status::Stopping) {
                            view.toggle(cx);
                        }
                    })),
            )
    }
}

impl Render for Dashboard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        col()
            .id("noscreen")
            .track_focus(&self.focus)
            .on_action(|_: &Next, window, _| window.focus_next())
            .on_action(|_: &Previous, window, _| window.focus_prev())
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(66.))
                    .flex_none()
                    .px(px(30.))
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(icon("logo.png", 32.))
                            .child(
                                label("NoScreen", 18., TEXT)
                                    .font_weight(gpui::FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(
                        div().flex().items_center().gap_2().children(
                            [
                                (false, "share-tab", "Share"),
                                (true, "nearby-tab", "Nearby PCs"),
                            ]
                            .into_iter()
                            .map(|(nearby, id, title)| {
                                option(
                                    id,
                                    self.show_nearby == nearby,
                                    true,
                                    if nearby { 2 } else { 1 },
                                )
                                .flex()
                                .items_center()
                                .h_8()
                                .px_3()
                                .child(label(title, 13., TEXT))
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.show_nearby = nearby;
                                        cx.notify();
                                    },
                                ))
                            }),
                        ),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_1p5()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(EDGE))
                            .bg(rgb(PANEL))
                            .child(label(platform_name(), 12., MUTED)),
                    ),
            )
            .when(self.show_nearby, |root| {
                root.child(
                    col()
                        .flex_1()
                        .id("nearby-content")
                        .overflow_y_scroll()
                        .px(px(30.))
                        .py(px(24.))
                        .child(self.nearby.clone()),
                )
            })
            .when(!self.show_nearby, |root| {
                root.child(
                    col()
                        .flex_1()
                        .id("content")
                        .overflow_y_scroll()
                        .px(px(30.))
                        .py(px(24.))
                        .gap(px(18.))
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .w_full()
                                .h(px(188.))
                                .flex_none()
                                .overflow_hidden()
                                .rounded_xl()
                                .border_1()
                                .border_color(rgb(0x374264))
                                .bg(rgb(0x1b2238))
                                .child(
                                    div()
                                        .absolute()
                                        .right_0()
                                        .top_0()
                                        .h_full()
                                        .w(px(470.))
                                        .child(embedded("displays.png").size_full()),
                                )
                                .child(
                                    col()
                                        .relative()
                                        .gap_2()
                                        .px(px(28.))
                                        .child(
                                            label("Second screen", 38., TEXT)
                                                .font_weight(gpui::FontWeight::SEMIBOLD),
                                        )
                                        .child(label(
                                            "Use a phone or another computer as an extra display.",
                                            15.,
                                            0xc2cbe7,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_4()
                                .w_full()
                                .flex_none()
                                .child(panel().w(gpui::relative(0.53)).child(self.connection(cx)))
                                .child(panel().flex_1().min_w_0().child(self.display(cx))),
                        )
                        .child(self.permissions(cx))
                        .child(self.footer(cx)),
                )
            })
    }
}

fn col() -> Div {
    div().flex().flex_col()
}

fn panel() -> Div {
    div()
        .p_4()
        .rounded_xl()
        .border_1()
        .border_color(rgb(EDGE))
        .bg(rgb(PANEL))
}

fn label(text: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size + 5.))
        .text_color(rgb(color))
        .child(text.into())
}

fn section_title(text: &'static str) -> Div {
    label(text, 16., TEXT).font_weight(gpui::FontWeight::SEMIBOLD)
}

fn icon(asset: &'static str, size: f32) -> gpui::Img {
    embedded(asset).size(px(size)).flex_none()
}

fn option(id: &'static str, selected: bool, enabled: bool, tab: isize) -> Stateful<Div> {
    div()
        .id(id)
        .rounded_lg()
        .border_1()
        .bg(rgb(if selected { SELECTED } else { BACKGROUND }))
        .border_color(rgb(if selected { 0x6477b0 } else { EDGE }))
        .when(enabled, |el| {
            el.tab_index(tab)
                .focus(|el| el.border_color(gpui::white()))
                .cursor_pointer()
                .hover(move |el| el.bg(rgb(if selected { 0x303b5d } else { HOVER })))
        })
}

fn embedded(asset: &'static str) -> gpui::Img {
    img(gpui::ImageSource::Resource(gpui::Resource::Embedded(
        asset.into(),
    )))
}
