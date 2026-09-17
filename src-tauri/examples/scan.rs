use std::time::Instant;
use tokenbar_lib::usage::{Range, Scanner};

fn main() {
    let t = Instant::now();
    let mut s = Scanner::new();
    s.refresh();
    println!("full scan: {:?}", t.elapsed());
    let t = Instant::now();
    s.refresh();
    println!("incremental: {:?}", t.elapsed());
    println!(
        "{}",
        serde_json::to_string_pretty(&s.summary(Range::All).total).unwrap()
    );
    let today = s.summary(Range::Today);
    println!("today: {}", serde_json::to_string(&today.total).unwrap());
    for m in s.summary(Range::All).by_model {
        println!(
            "{:20} {:>15} tok  ${:.2}",
            m.name,
            m.totals.tokens(),
            m.totals.cost
        );
    }
}
