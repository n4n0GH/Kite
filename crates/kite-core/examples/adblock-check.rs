//! Developer tool: what the content blocker does on a page, with a profile's lists (a copy of its `adblock` folder).
//!     cargo run -p kite-core --example adblock-check -- <adblock dir> <page address> script > script.js
//!     cargo run -p kite-core --example adblock-check -- <adblock dir> <page address> <type> <address>…
//! Without an `engine.dat` in the folder, one is built from the default lists' files there (named as Kite names them).
//!     cargo run --release -p kite-core --example adblock-check -- <adblock dir> time <file of lines: page type address>
//! says how long loading, judging those requests and a page's plan take.
//!     cargo run -p kite-core --example adblock-check -- <adblock dir> lost [<word>]
//! counts the rules of its lists that come to nothing, by why (and prints those whose reason has the word in it).
use kite_core::adblock::AdBlock;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[2] == "lost" {
        let mut all = std::collections::BTreeMap::<String, usize>::new();
        for file in std::fs::read_dir(&a[1]).expect("a folder").flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "txt")) {
            let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let lost = kite_core::adblock::left_out(&text, name.contains("uAssets"));
            println!("{} of {} lines: {name}", lost.len(), text.lines().count());
            for (why, line) in lost {
                if a.get(3).is_some_and(|word| why.contains(word.as_str())) {
                    println!("    {line}");
                }
                *all.entry(why).or_default() += 1;
            }
        }
        for (why, n) in all {
            println!("{n:6} {why}");
        }
        return;
    }
    let blocker = AdBlock::new(a[1].clone().into());
    let started = std::time::Instant::now();
    if !blocker.load_cached() {
        let lists = kite_core::settings::defaults().remove("adblock.subscriptions").expect("the default lists");
        let lists: Vec<kite_core::adblock::Subscription> = serde_json::from_value(lists).expect("lists");
        eprintln!("{} lines of filters", blocker.rebuild(|| (lists.clone(), String::new()), false).expect("an engine").0);
    }
    if a[2] == "time" {
        println!("loaded in {:.1} ms", started.elapsed().as_secs_f64() * 1e3);
        let text = std::fs::read_to_string(&a[3]).expect("the requests");
        let asked: Vec<Vec<&str>> = text.lines().map(|l| l.split(' ').collect()).filter(|l: &Vec<&str>| l.len() == 3).collect();
        for round in ["first", "again", "again"] {
            let started = std::time::Instant::now();
            let stopped = asked.iter().filter(|r| blocker.check(r[2], r[0], r[1]) != kite_core::adblock::Verdict::Allow).count();
            println!("{round}: {:.1} µs a request, {stopped} of {} stopped", started.elapsed().as_secs_f64() * 1e6 / asked.len() as f64, asked.len());
        }
        let started = std::time::Instant::now();
        for r in &asked {
            std::hint::black_box(blocker.page_plan(r[0]));
        }
        println!("{:.1} µs a page's plan", started.elapsed().as_secs_f64() * 1e6 / asked.len() as f64);
        return;
    }
    if a[3] == "script" {
        let plan = blocker.page_plan(&a[2]).expect("a plan");
        println!("{}", plan.script);
        eprintln!("{} selectors, {} procedural, {} bytes of script", plan.hide.len(), plan.procedural.len(), plan.script.len());
        return;
    }
    for url in &a[4..] {
        println!("{:?}  {url}", blocker.check(url, &a[2], &a[3]));
    }
}
