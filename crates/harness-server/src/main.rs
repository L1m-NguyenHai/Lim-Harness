use harness_server::cli::{self, Command};
use std::process::ExitCode;

fn main() -> ExitCode {
    let result = cli::parse(std::env::args().skip(1)).and_then(|command| match command {
        Command::Help => {
            print!("{}", cli::HELP);
            Ok(())
        }
        Command::Serve(config) => tokio::runtime::Runtime::new().map_err(|e| e.to_string())?.block_on(cli::serve(*config)),
        Command::Check { upstream, model } => tokio::runtime::Runtime::new().map_err(|e| e.to_string())?.block_on(cli::check(&upstream, model.as_deref())),
        Command::User { data, action, name } => cli::user(&data, &action, &name).map(|text| println!("{text}")),
        Command::Activity { data, lines } => cli::activity(&data, lines).map(|text| println!("{text}")),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
