use remakelive_host::{stdio, HostBuilder};
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let host = HostBuilder::new(())
        .command("echo", |_, params| async move { Ok(params) })
        .build();
    stdio::serve(&host, 65536).await
}
