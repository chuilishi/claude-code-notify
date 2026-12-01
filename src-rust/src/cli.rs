//! CLI argument parsing for ToastWindow.
//!
//! Modes: --save, --notify, --input, --failure, --notify-show, --cleanup
//! Flags: --debug/-d, --kind <done|input|error>, --session <val>, --message <val>, --title <val>

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Mode {
    Save,
    Notify,
    Input,
    Failure,
    NotifyShow,
    Cleanup,
    None,
}

#[derive(Debug)]
pub struct Args {
    pub mode: Mode,
    pub debug: bool,
    pub kind: String,
    pub session: String,
    pub message: String,
    pub title: String,
}

pub fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().collect();
    let mut result = Args {
        mode: Mode::None,
        debug: false,
        kind: String::new(),
        session: String::new(),
        message: String::new(),
        title: String::new(),
    };

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--save" => result.mode = Mode::Save,
            "--notify" => result.mode = Mode::Notify,
            "--input" => result.mode = Mode::Input,
            "--failure" => result.mode = Mode::Failure,
            "--notify-show" => result.mode = Mode::NotifyShow,
            "--cleanup" => result.mode = Mode::Cleanup,
            "--debug" | "-d" => result.debug = true,
            // Pre-1.2 spelling, kept so a toast spawned across an update still renders
            "--input-mode" => result.kind = "input".to_string(),
            "--kind" => {
                i += 1;
                if i < args.len() {
                    result.kind = args[i].clone();
                }
            }
            "--session" => {
                i += 1;
                if i < args.len() {
                    result.session = args[i].clone();
                }
            }
            "--message" => {
                i += 1;
                if i < args.len() {
                    result.message = args[i].clone();
                }
            }
            "--title" => {
                i += 1;
                if i < args.len() {
                    result.title = args[i].clone();
                }
            }
            _ => {}
        }
        i += 1;
    }

    result
}
