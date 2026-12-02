//! The `codedon-mcp` binary: MCP over stdio, a thin client of the running engine.
//!
//! Startup is fail-closed: no engine URL/token prints one actionable line and exits 3, so an agent
//! that launched us gets a real error instead of a server with an empty tool list.

fn main() -> std::process::ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("codedon-mcp: cannot start the async runtime: {error}");
            return std::process::ExitCode::from(3);
        }
    };
    runtime.block_on(async {
        let client = match codedon_mcp::EngineClient::from_env() {
            Ok(client) => client,
            Err(error) => {
                eprintln!(
                    "codedon-mcp: {error}\n\nset CODEDON_ENGINE_URL=http://127.0.0.1:<port> and \
                     CODEDON_ENGINE_TOKEN_FILE=<engine data dir>/token (or CODEDON_ENGINE_TOKEN) \
                     before launching this server"
                );
                return std::process::ExitCode::from(3);
            }
        };
        match codedon_mcp::serve_stdio(client).await {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("codedon-mcp: {error}");
                std::process::ExitCode::from(1)
            }
        }
    })
}
