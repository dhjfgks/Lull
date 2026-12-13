mod activity;
mod app;
mod dashboard;
mod icons;
mod menubar;
mod sampler;
mod settings;
mod update;
mod version;

use activity::Page;
use cpui_desktop::{Acquired, SingleInstance};

// Local development only; not a registered bundle identifier.
const ID: &str = "local.dev.lull";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (open, eco, page) = match args.as_slice() {
        [] => (false, false, Page::Overview),
        [flag] if flag == "--open" => (true, false, Page::Overview),
        [flag] if flag == "--eco" => (true, true, Page::Overview),
        [flag] if flag == "--processes" => (true, false, Page::Processes),
        [flag] if flag == "--history" => (true, false, Page::History),
        [flag] if flag == "--hardware" => (true, false, Page::Hardware),
        [flag] if flag == "--disk" => (true, false, Page::Disk),
        [flag] if flag == "--popover" => (false, false, Page::Overview),
        [flag] if flag == "--quit" => {
            // No running instance: acquiring and dropping the lock is a no-op.
            drop(SingleInstance::acquire(ID)?);
            return Ok(());
        }
        _ => {
            return Err(
                "usage: lull-ui [--open|--history|--hardware|--eco|--processes|--disk|--popover|--quit]"
                    .into(),
            );
        }
    };
    if let Acquired::Held(instance) = SingleInstance::acquire(ID)? {
        cpui::run_in_background(
            cpui::Options::new("Lull"),
            app::Lull::new(
                instance,
                open,
                eco,
                page,
                args.iter().any(|a| a == "--popover"),
            ),
        )?;
    }
    Ok(())
}
