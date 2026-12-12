use loi::complete::completions;

fn main() {
    let source = "flow main => i32 {\n    mut alpha: i32 <- 1\n    \n}\n";
    let items = completions(source, "main.loi", 3, 5);
    println!("Total items: {}", items.len());
    for item in &items {
        println!(
            "  kind={} label={} detail={}",
            item.kind, item.label, item.detail
        );
    }
    // Check for mut
    let has_mut = items.iter().any(|i| i.label == "mut");
    println!("Has mut: {}", has_mut);
    // Count keywords
    let keywords: Vec<_> = items.iter().filter(|i| i.kind == 14).collect();
    println!("Keywords count: {}", keywords.len());
    for k in &keywords {
        println!("  {}", k.label);
    }
}
