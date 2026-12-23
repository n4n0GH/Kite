//! Developer tool: what the content blocker does on a page, with a profile's lists (a copy of its `adblock` folder).
//!     cargo run -p kite-core --example adblock-check -- <adblock dir> <page address> script > script.js
//!     cargo run -p kite-core --example adblock-check -- <adblock dir> <page address> <type> <address>…
use kite_core::adblock::AdBlock;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let blocker = AdBlock::new(a[1].clone().into());
    assert!(blocker.load_cached(), "no engine.dat in {}", a[1]);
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
