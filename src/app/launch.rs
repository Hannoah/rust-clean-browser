//! Command-line launch options.

/// CLI launch options (supports normal launch, file/URL open, and tab-detach `--new-window`).
#[derive(Debug, Default, PartialEq)]
pub struct LaunchOptions {
    pub initial_url: Option<String>,
    pub new_window: bool,
    pub js_mode: bool,
    pub reader_mode: bool,
    pub zoom: Option<f32>,
    /// Initial window position in physical screen coordinates.
    pub position: Option<(i32, i32)>,
    /// Initial window surface size in logical pixels.
    pub size: Option<(u32, u32)>,
    /// `--import-bookmarks` (run by the installer): import Chrome bookmarks and exit.
    pub import_bookmarks: bool,
    /// `--popup`: a page's `window.open` popup; minimal chrome (title + read-only address).
    pub popup: bool,
    /// `--follow dx,dy`: a tab torn off mid-drag. The window opens with the cursor at `(dx, dy)`
    /// (physical px from its top-left) and follows the pointer until the button is released.
    pub follow: Option<(i32, i32)>,
    /// `--restore-window idx`: restore window `idx` from the saved session snapshot.
    pub restore_window: Option<usize>,
    /// `--mcp`: run as a stdio MCP server forwarding safe browser tools to a running window.
    pub mcp: bool,
    /// `--incognito`: isolated private window (no history/cookies/session/cache disk writes).
    pub incognito: bool,
}

impl LaunchOptions {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        let mut opts = Self::default();
        let mut iter = args.into_iter();
        let mut positional_only = false;
        while let Some(arg) = iter.next() {
            if !positional_only {
                match arg.as_str() {
                    "--" => {
                        positional_only = true;
                        continue;
                    }
                    "--new-window" => {
                        opts.new_window = true;
                        continue;
                    }
                    "--js" => {
                        opts.js_mode = true;
                        continue;
                    }
                    "--reader" => {
                        opts.reader_mode = true;
                        continue;
                    }
                    "--import-bookmarks" => {
                        opts.import_bookmarks = true;
                        continue;
                    }
                    "--popup" => {
                        opts.popup = true;
                        continue;
                    }
                    "--mcp" => {
                        opts.mcp = true;
                        continue;
                    }
                    "--incognito" => {
                        opts.incognito = true;
                        continue;
                    }
                    "--zoom" => {
                        if let Some(val) = iter.next()
                            && let Ok(z) = val.parse::<f32>()
                            && z.is_finite()
                        {
                            opts.zoom = Some(((z * 10.0).round() / 10.0).clamp(0.3, 3.0));
                        }
                        continue;
                    }
                    "--pos" => {
                        if let Some(val) = iter.next()
                            && let Some((xs, ys)) = val.split_once(',')
                            && let (Ok(x), Ok(y)) = (xs.parse::<i32>(), ys.parse::<i32>())
                        {
                            opts.position = Some((x, y));
                        }
                        continue;
                    }
                    "--follow" => {
                        if let Some(val) = iter.next()
                            && let Some((xs, ys)) = val.split_once(',')
                            && let (Ok(x), Ok(y)) = (xs.parse::<i32>(), ys.parse::<i32>())
                        {
                            opts.follow = Some((x.clamp(0, 4000), y.clamp(0, 400)));
                        }
                        continue;
                    }
                    "--size" => {
                        if let Some(val) = iter.next()
                            && let Some((ws, hs)) = val.split_once('x')
                            && let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>())
                        {
                            opts.size = Some((w.clamp(300, 4096), h.clamp(200, 2160)));
                        }
                        continue;
                    }
                    "--restore-window" => {
                        if let Some(val) = iter.next()
                            && let Ok(idx) = val.parse::<usize>()
                        {
                            opts.restore_window = Some(idx);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            if opts.initial_url.is_none() {
                opts.initial_url = Some(arg);
            }
        }
        opts
    }

    pub(super) fn to_args(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.new_window {
            out.push("--new-window".to_string());
        }
        if self.js_mode {
            out.push("--js".to_string());
        }
        if self.reader_mode {
            out.push("--reader".to_string());
        }
        if self.popup {
            out.push("--popup".to_string());
        }
        if self.incognito {
            out.push("--incognito".to_string());
        }
        if let Some(z) = self.zoom {
            out.push("--zoom".to_string());
            out.push(format!("{z:.1}"));
        }
        if let Some((x, y)) = self.position {
            out.push("--pos".to_string());
            out.push(format!("{x},{y}"));
        }
        if let Some((x, y)) = self.follow {
            out.push("--follow".to_string());
            out.push(format!("{x},{y}"));
        }
        if let Some((w, h)) = self.size {
            out.push("--size".to_string());
            out.push(format!("{w}x{h}"));
        }
        if let Some(idx) = self.restore_window {
            out.push("--restore-window".to_string());
            out.push(idx.to_string());
        }
        if let Some(url) = &self.initial_url {
            out.push("--".to_string());
            out.push(url.clone());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_options_round_trip_cli_args() {
        let opts = LaunchOptions {
            initial_url: Some("https://example.com/a?x=1".to_string()),
            new_window: true,
            js_mode: true,
            reader_mode: false,
            zoom: Some(1.3),
            position: Some((-200, 140)),
            size: Some((1100, 760)),
            restore_window: Some(2),
            incognito: true,
            ..Default::default()
        };
        assert_eq!(LaunchOptions::from_args(opts.to_args()), opts);
        // The installer's hook flag never opens a URL.
        let hook = LaunchOptions::from_args(["--import-bookmarks".to_string()]);
        assert!(hook.import_bookmarks && hook.initial_url.is_none());

        // Plain URL / local path stays compatible with single-instance forwarding.
        let plain = LaunchOptions::from_args(["https://rust-lang.org".to_string()]);
        assert!(!plain.new_window);
        assert_eq!(plain.initial_url.as_deref(), Some("https://rust-lang.org"));

        // `--` protects URLs/paths that begin with `-`.
        let dashed = LaunchOptions::from_args(["--new-window".into(), "--".into(), "-weird.html".into()]);
        assert!(dashed.new_window);
        assert_eq!(dashed.initial_url.as_deref(), Some("-weird.html"));
    }
}
