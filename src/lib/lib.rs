pub mod api;
pub mod debug;
pub mod error;
pub mod matrix;
pub mod modules;
pub mod serde_helpers;
pub mod teams;

pub type OhMyOledResult<T> = Result<T, error::OhMyOledError>;

pub fn get_input() -> Option<String> {
    let mut buffer = String::new();
    while std::io::stdin().read_line(&mut buffer).is_err() {
        println!("Please enter your data again");
    }
    let input = buffer.trim().to_owned();
    if input.is_empty() {
        None
    } else {
        Some(input)
    }
}
