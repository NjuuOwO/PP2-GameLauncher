//! Command line flags (port of `CommandLineArg.cs`).

use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct Args {
    pub skip_upnp: bool,
    pub auto_run: bool,
    pub debug: bool,
    pub hide_on_start: bool,
    pub online_mode: bool,
    pub direct: bool,
    pub debug_ui: bool,
}

static ARGS: OnceLock<Args> = OnceLock::new();

pub fn parse() -> &'static Args {
    ARGS.get_or_init(|| {
        let mut a = Args {
            skip_upnp: false,
            auto_run: false,
            debug: false,
            hide_on_start: true,
            online_mode: true,
            direct: false,
            debug_ui: false,
        };
        // The original matched with `Contains`, keep that behaviour.
        for arg in std::env::args().skip(1) {
            if arg.contains("-Skipupnp") {
                a.skip_upnp = true;
            }
            if arg.contains("-AutoRun") {
                a.auto_run = true;
            }
            if arg.contains("-debug") {
                a.debug = true;
            }
            if arg.contains("-noHide") {
                a.hide_on_start = false;
            }
            if arg.contains("-offline") {
                a.online_mode = false;
            }
            if arg.contains("-direct") {
                a.direct = true;
            }
            if arg.contains("-uiDebug") {
                a.debug_ui = true;
            }
        }
        a
    })
}

pub fn get() -> &'static Args {
    parse()
}
