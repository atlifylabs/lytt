//! Verify delayed receipt against a disposable profile with a known track.
//! Use the same reader as the desktop app. Never open the default library.
use anyhow::{Context, Result, ensure};
use atlify_heim::{App, Home};
use lytt_sync::heim::{Library, Position, sync};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let data = std::path::PathBuf::from(args.next().context("test data directory")?);
    let track = args
        .next()
        .context("relative media path")?
        .to_string_lossy()
        .into_owned();
    ensure!(data.is_absolute());
    let home = Home::new(&data, App::Lytt);
    let known = Library::from([(track.clone(), Position::default())]);
    let (report, seen) = sync(&home, &known, false).await?;
    let state = seen.get(&track).context("no matching checkpoint")?;
    println!(
        "received={} position_ms={} listened={}",
        report.received, state.position_ms, state.listened
    );
    Ok(())
}
