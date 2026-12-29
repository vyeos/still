//! Linux: the desktop's print portal, or CUPS directly where there is none.

use std::collections::HashMap;
use std::fs::File;
use std::future::poll_fn;
use std::io::{Seek, Write};
use std::pin::pin;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context as _, Result, bail};
use ashpd::WindowIdentifier;
use ashpd::zbus::{
    self, Connection, Proxy,
    export::{futures_core::Stream, serde::Serialize},
    zvariant::{DynamicType, Fd, OwnedValue, Value},
};
use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

use super::pdf::{self, Paper};
use super::{Job, Outcome};

const NO_PRINTER: &str = "No printer is set up on this computer. Add one in the system's settings.";

/// The window the dialog belongs to. The portal gets by without it.
#[derive(Clone, Copy)]
pub struct Owner(Option<(RawWindowHandle, RawDisplayHandle)>);

impl Owner {
    pub fn of(window: &Window) -> Owner {
        let window_handle = HasWindowHandle::window_handle(window).ok().map(|handle| handle.as_raw());
        Owner(window_handle.zip(HasDisplayHandle::display_handle(window).ok().map(|handle| handle.as_raw())))
    }

    /// What the portal calls it, for as long as this is kept.
    async fn identifier(self) -> Option<WindowIdentifier> {
        let (window, display) = self.0?;
        WindowIdentifier::from_raw_handle(&window, Some(&display)).await
    }
}

type Options = HashMap<&'static str, Value<'static>>;
type Answers = HashMap<String, OwnedValue>;

/// What a request to the portal ends with when all went well.
const DONE: u32 = 0;

pub async fn print(job: &Job, owner: Owner) -> Result<Outcome> {
    // No desktop portal, or one that can't print: straight to CUPS.
    let Ok(bus) = Connection::session().await else { return Ok(Outcome::Choose(printers()?)) };
    let owner = owner.identifier().await;
    let parent = owner.as_ref().map(ToString::to_string).unwrap_or_default();
    let asked = request(&bus, "PreparePrint", Options::from([("modal", true.into())]), |options| {
        (&parent, &job.title, Options::new(), Options::new(), options)
    });
    let Ok((ended, answers)) = asked.await else { return Ok(Outcome::Choose(printers()?)) };
    let token = answers.get("token").and_then(|token| u32::try_from(token).ok());
    // GNOME's says "other" rather than "cancelled" when Esc closes it.
    let Some(token) = token.filter(|_| ended == DONE) else { return Ok(Outcome::Cancelled) };

    let setup: Option<Answers> = answers.get("page-setup").and_then(|setup| setup.try_clone().ok()?.try_into().ok());
    let mut file = tempfile()?;
    file.write_all(&pdf::page(job, paper(&setup.unwrap_or_default()))?)
        .and_then(|()| file.rewind())
        .context("Can't write the page")?;
    let options = Options::from([("token", token.into()), ("modal", true.into())]);
    match request(&bus, "Print", options, |options| (&parent, &job.title, Fd::from(&file), options)).await {
        // KDE's portal takes the exit code of `lpr` for its answer, and that is
        // 0, "failed", when all went well.
        Ok((ended, _)) if ended == DONE || on_kde() => Ok(Outcome::Sent),
        Ok(_) => bail!("Can't print: the printer didn't take the page."),
        Err(err) => bail!("Can't print: {err}."),
    }
}

/// Calls one of the print portal's two methods, and waits for how it ended.
///
/// `ashpd` has both, but can't read the settings GNOME's portal answers with.
async fn request<B: Serialize + DynamicType>(
    bus: &Connection,
    method: &str,
    mut options: Options,
    body: impl FnOnce(Options) -> B,
) -> zbus::Result<(u32, Answers)> {
    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    // The answer is a signal from an object whose name is known beforehand, so
    // as not to miss it.
    let token = format!("still{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let me = bus.unique_name().map_or("", |name| name.as_str()).trim_start_matches(':').replace('.', "_");
    let path = format!("/org/freedesktop/portal/desktop/request/{me}/{token}");
    let request = Proxy::new(bus, PORTAL, path, "org.freedesktop.portal.Request").await?;
    let mut answers = pin!(request.receive_signal("Response").await?);

    options.insert("handle_token", token.into());
    let print = Some("org.freedesktop.portal.Print");
    bus.call_method(Some(PORTAL), "/org/freedesktop/portal/desktop", print, method, &body(options)).await?;
    let answer = poll_fn(|cx| answers.as_mut().poll_next(cx)).await;
    answer.ok_or(zbus::Error::InvalidReply)?.body().deserialize()
}

fn on_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.split(':').any(|d| d.eq_ignore_ascii_case("kde")))
}

/// The paper chosen, as it is held: its size is always given upright.
fn paper(setup: &Answers) -> Paper {
    let usual = Paper::default();
    let number = |name: &str| setup.get(name).and_then(|value| f64::try_from(value).ok());
    let size = (number("Width").unwrap_or(usual.size.0), number("Height").unwrap_or(usual.size.1));
    let way = setup.get("Orientation").and_then(|value| <&str>::try_from(value).ok());
    let sideways = way.is_some_and(|way| way.ends_with("landscape"));
    let margin = |side: &str| number(side).unwrap_or(usual.margins[0]);
    Paper {
        size: if sideways { (size.1, size.0) } else { size },
        margins: ["MarginLeft", "MarginTop", "MarginRight", "MarginBottom"].map(margin),
    }
}

/// A file without a name, gone once it is closed.
fn tempfile() -> Result<File> {
    let path = std::env::temp_dir().join(format!("still-print-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let file = File::options().read(true).write(true).create_new(true).open(&path).context("Can't write the page")?;
    let _ = std::fs::remove_file(&path);
    Ok(file)
}

/// CUPS's printers, its usual one first.
fn printers() -> Result<Vec<String>> {
    let ask = |args: &[&str]| -> Option<String> {
        let out = Command::new("lpstat").args(args).env("LC_ALL", "C").stderr(Stdio::null()).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let list = listed(&ask(&["-e"]).unwrap_or_default(), &ask(&["-d"]).unwrap_or_default());
    if list.is_empty() { bail!(NO_PRINTER) } else { Ok(list) }
}

fn listed(all: &str, usual: &str) -> Vec<String> {
    let usual = usual.trim().rsplit_once(": ").map(|(_, name)| name);
    let mut list: Vec<String> = all.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    list.sort_by_key(|name| Some(name.as_str()) != usual);
    list
}

pub fn print_on(job: &Job, printer: &str) -> Result<()> {
    let page = pdf::page(job, Paper::default())?;
    let mut lp = Command::new("lp")
        .args(["-d", printer, "-t", &job.title, "-o", "fit-to-page", "--", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("Can't start the system's print command, lp")?;
    let sent = lp.stdin.take().expect("piped").write_all(&page);
    let done = lp.wait_with_output().context("Can't print")?;
    if !done.status.success() || sent.is_err() {
        let why = String::from_utf8_lossy(&done.stderr);
        bail!("Can't print: {}", why.trim().trim_start_matches("lp: "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_printer_comes_first() {
        let all = "Hall\nOffice_Laser\nPhotos\n";
        assert_eq!(listed(all, "system default destination: Office_Laser\n"), ["Office_Laser", "Hall", "Photos"]);
        assert_eq!(listed(all, "no system default destination\n"), ["Hall", "Office_Laser", "Photos"]);
        assert!(listed("", "").is_empty());
    }

    #[test]
    fn paper_is_turned_as_it_was_asked_for() {
        let number = |v: f64| Value::from(v).try_into().unwrap();
        let mut setup: Answers = [("Width", 216.), ("Height", 279.), ("MarginTop", 10.)]
            .map(|(name, v)| (name.to_string(), number(v)))
            .into();
        setup.insert("Orientation".into(), Value::from("reverse-landscape").try_into().unwrap());
        let paper = paper(&setup);
        assert_eq!((paper.size, paper.margins), ((279., 216.), [6., 10., 6., 6.]));
        let mut file = tempfile().unwrap();
        file.write_all(b"page").unwrap();
    }
}
