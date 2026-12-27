//! Match the checked receipt predicate at the wire boundary, including u64::MAX.
use vramshift_contracts::Proposal;
fn main() {
    let edge = [0, 1, 2, u64::MAX];
    let keys: Vec<_> = edge
        .into_iter()
        .flat_map(|generation| edge.map(|serial| Proposal { generation, serial }))
        .collect();
    for expected in &keys {
        for reply in &keys {
            for choice in edge {
                for count in edge {
                    println!(
                        "{}",
                        expected.accepts(*reply, choice, usize::try_from(count).unwrap())
                    );
                }
            }
        }
    }
}
