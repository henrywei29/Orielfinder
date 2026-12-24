//! Read-only inspection. Deliberately contains no mutation or properties request.
use oriel_shell::{BinBackend, BinEvent, HomeEvent, HomeService, NativeBin, RecycleService};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

fn main() -> std::process::ExitCode {
    let (tx, rx) = mpsc::channel();
    let home_tx = tx.clone();
    let bin = RecycleService::start(
        Box::new(|| NativeBin::new().map(|b| Box::new(b) as Box<dyn BinBackend>)),
        move || {
            let _ = tx.send(());
        },
    );
    let home = HomeService::start(move || {
        let _ = home_tx.send(());
    });
    bin.enumerate();
    bin.totals();
    home.request();
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut listing, mut totals, mut drives, mut favorites) = (false, false, false, false);
    let mut failed = false;
    while !(listing && totals && drives && favorites) && Instant::now() < deadline {
        for event in bin.take_results() {
            match event {
                BinEvent::Listing { items, skipped, .. } => {
                    println!("bin: items={} skipped={skipped}", items.len());
                    println!(
                        "bin fields: deleted={} size={} original_folder={} extension={} folders={}",
                        items.iter().filter(|i| i.deleted.is_some()).count(),
                        items.iter().filter(|i| i.size.is_some()).count(),
                        items
                            .iter()
                            .filter(|i| !i.original_folder.as_os_str().is_empty())
                            .count(),
                        items
                            .iter()
                            .filter(|i| Path::new(&i.name).extension().is_some())
                            .count(),
                        items.iter().filter(|i| i.is_folder).count()
                    );
                    listing = true;
                }
                BinEvent::ListingFailed { error, .. } => {
                    println!("bin listing error: {error:?}");
                    listing = true;
                    failed = true;
                }
                BinEvent::Totals(result) => {
                    match result {
                        Ok(t) => println!("bin totals: items={} bytes={}", t.items, t.bytes),
                        Err(e) => {
                            println!("bin totals error: {e:?}");
                            failed = true;
                        }
                    }
                    totals = true;
                }
                _ => {}
            }
        }
        for event in home.take_results() {
            match event {
                HomeEvent::Drives {
                    drives: rows,
                    complete,
                    cloud,
                    ..
                } => {
                    println!(
                        "drives: count={} complete={complete} cloud={}",
                        rows.len(),
                        cloud.len()
                    );
                    for (index, drive) in rows.iter().enumerate() {
                        println!("drive shape: index={index} kind={:?} sizes={} label_present={} unc_present={}",drive.kind,
                        drive.total.is_some() && drive.free.is_some(),!drive.label.is_empty(),drive.unc.is_some());
                    }
                    drives |= complete;
                }
                HomeEvent::Favorites {
                    favorites: rows,
                    source,
                    ..
                } => {
                    println!("favorites: count={} source={source:?}", rows.len());
                    favorites = true;
                }
            }
        }
        if !(listing && totals && drives && favorites) {
            let _ = rx.recv_timeout(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(1)),
            );
        }
    }
    if !(listing && totals && drives && favorites) {
        println!("probe timed out");
        failed = true;
    }
    let bin_stopped = bin.shutdown(Duration::from_millis(100));
    let home_stopped = home.shutdown(Duration::from_millis(100));
    println!("shutdown: bin={bin_stopped} home={home_stopped}");
    if failed {
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
