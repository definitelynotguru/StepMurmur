use rune::{AppSpec, Cx, El, col, text};

#[derive(Default)]
struct BootState;

fn view(_: &BootState, _: &mut Cx<BootState>) -> El {
    col().w_full().h_full().center().child(text("StepMurmur"))
}

fn main() {
    rune::run(AppSpec::new("StepMurmur", (960.0, 640.0), BootState::default, view));
}
