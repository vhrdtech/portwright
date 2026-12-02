use portwright_cli::{cli, commands, completion, context, exit, output};

fn main() -> std::process::ExitCode {
    completion::complete_if_asked();
    // also under `watch` or a script: a pw that holds the dongle hands it to the ww hub when another program asks
    portwright_core::set_client_kind(portwright_core::ClientKind::Cli);
    let cli = cli::Cli::parse_styled();
    let ctx = context::Context::from_cli(&cli);

    let exit_code = match commands::dispatch(&ctx, cli.command) {
        Ok(code) => code,
        // `pw power status | head -2`: a reader that went away is not an error (CLI-48)
        Err(err) if exit::is_broken_pipe(&err) => exit::ExitCode::Success,
        Err(err) => {
            let code = exit::ExitCode::from(&err);
            // text: one line; json / jsonl: one json object (CLI-52). Nothing more to do if stderr is gone too.
            let _ = output::report_error(ctx.format, &err, code, &mut std::io::stderr().lock());
            code
        }
    };
    exit_code.into()
}
