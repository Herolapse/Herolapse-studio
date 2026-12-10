use std::process::ExitCode;

use herolapse_studio::app_info;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        let info = app_info();
        println!("{} {}", info.name, info.version);
        return ExitCode::SUCCESS;
    }

    if args.len() == 1 && (args[0] == "--version" || args[0] == "-V") {
        let info = app_info();
        println!("{} {}", info.name, info.version);
        return ExitCode::SUCCESS;
    }

    eprintln!(
        "error: unrecognized argument(s): {}\nusage: herolapse-studio [--version]",
        args.join(" ")
    );
    ExitCode::from(2)
}
