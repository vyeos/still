//! Linux: the desktop's print portal, or CUPS directly where there is none.

use std::fs::File;
use std::io::{Seek, Write};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, anyhow, bail};
use ashpd::desktop::ResponseError;
use ashpd::desktop::print::{Orientation, PageSetup, PreparePrint, PrintProxy, Settings};
use gpui::Window;

use super::pdf::{self, Paper};
use super::{Job, Outcome};

const NO_PRINTER: &str = "No printer is set up on this computer. Add one in the system's settings.";

/// The window the dialog belongs to; the portal gets by without it.
#[derive(Clone, Copy)]
pub struct Owner;

impl Owner {
    pub fn of(_: &Window) -> Owner {
        Owner
    }
}

pub async fn print(job: &Job, _: Owner) -> Result<Outcome> {
    let answer = match ask(job).await {
        Ok(answer) => answer,
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => return Ok(Outcome::Cancelled),
        // No desktop portal, or one that can't print: straight to CUPS.
        Err(_) => return Ok(Outcome::Choose(printers()?)),
    };
    let (proxy, answer) = answer;
    let mut file = tempfile()?;
    file.write_all(&pdf::page(job, paper(&answer.page_setup))?)
        .and_then(|()| file.rewind())
        .context("Can't write the page")?;
    match proxy.print(None, &job.title, &file, Some(answer.token), true).await.and_then(|request| request.response()) {
        Ok(()) => Ok(Outcome::Sent),
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => Ok(Outcome::Cancelled),
        Err(err) => Err(anyhow!("Can't print: {err}.")),
    }
}

async fn ask(job: &Job) -> ashpd::Result<(PrintProxy<'static>, PreparePrint)> {
    let proxy = PrintProxy::new().await?;
    let (w, h) = job.pixels.dimensions();
    let way = if w > h { Orientation::Landscape } else { Orientation::Portrait };
    let settings = Settings::default().orientation(way);
    let setup = PageSetup::default().orientation(way);
    let answer = proxy.prepare_print(None, &job.title, settings, setup, None, true).await?.response()?;
    Ok((proxy, answer))
}

/// The paper chosen, as it is held: its size is always given upright.
fn paper(setup: &PageSetup) -> Paper {
    let usual = Paper::default();
    let size = (setup.width.unwrap_or(usual.size.0), setup.height.unwrap_or(usual.size.1));
    let sideways = matches!(setup.orientation, Some(Orientation::Landscape | Orientation::ReverseLandscape));
    let margin = |side: Option<f64>| side.unwrap_or(usual.margins[0]);
    Paper {
        size: if sideways { (size.1, size.0) } else { size },
        margins: [setup.margin_left, setup.margin_top, setup.margin_right, setup.margin_bottom].map(margin),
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
        let setup = PageSetup::default().width(216.).height(279.).margin_top(10.).orientation(Orientation::Landscape);
        let paper = paper(&setup);
        assert_eq!((paper.size, paper.margins), ((279., 216.), [6., 10., 6., 6.]));
        let mut file = tempfile().unwrap();
        file.write_all(b"page").unwrap();
    }
}
