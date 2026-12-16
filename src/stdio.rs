use tokio::io::{self, BufReader, Stdin, Stdout};
pub fn streams() -> (BufReader<Stdin>, Stdout) {
    (BufReader::new(io::stdin()), io::stdout())
}
pub async fn serve(host: &impl crate::Dispatch, limit: usize) -> io::Result<()> {
    let (reader, writer) = streams();
    crate::rpc::serve(reader, writer, host, limit).await
}
