use anyhow::Result;
use herdr_client::{HerdrClient, extract_context};

#[tokio::main]
async fn main() -> Result<()> {
    let client = HerdrClient::connect().await?;
    println!(
        "Connected to herdr-core '{}' v{} (framed={})",
        client.hello().core.name,
        client.hello().version,
        client.hello().framed
    );

    let status = client.server_status().await?;
    println!(
        "Server PID {}: {} live, {} finished terminals",
        status.pid, status.live, status.finished
    );

    let list = client.terminal_list(false).await?;
    let agents: Vec<_> = list.terminals.iter().filter(|t| t.is_agent()).collect();
    println!(
        "Live terminals: {} total ({} coding agents)",
        list.terminals.len(),
        agents.len()
    );

    for t in agents.iter().take(5) {
        let read = client.terminal_read(&t.address, 30).await?;
        let ctx = extract_context(t, &read.text, 0);
        println!(
            "  [{}] {} | {} | state={} | turn={}/seen={} | headline={}",
            t.address,
            t.project_name(),
            t.display_name(),
            t.effective_state().label(),
            t.turn,
            t.seen_turn(),
            ctx.headline
        );
    }

    let (sub, mut stream) = client.events_subscribe(Vec::new()).await?;
    println!(
        "Subscribed on channel {:?}, seq={} ({} terminals in snapshot)",
        sub.channel,
        sub.seq,
        sub.terminals.len()
    );

    // Wait briefly for any live event or timeout cleanly (proves stream works without hanging)
    let _ = tokio::time::timeout(std::time::Duration::from_millis(500), stream.next_event()).await;
    println!("Smoke test passed!");
    Ok(())
}
