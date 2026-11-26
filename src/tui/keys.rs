use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Top,
    Bottom,
    Parent,
    Enter,
    Open,
    Home,
    Hidden,
    View,
    Sort,
    Reverse,
    Filter,
    Mark,
    MarkAll,
    Yank,
    Cut,
    Paste,
    Rename,
    Create,
    Trash,
    CopyPath,
    Escape,
    Reload,
    Extract,
    Edit,
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    GoTab(usize),
    Quit { cd: bool },
}

pub fn action(key: KeyEvent) -> Option<Action> {
    use Action::*;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    Some(match key.code {
        KeyCode::Char('c') if ctrl => Quit { cd: false },
        KeyCode::Char('d') if ctrl => PageDown,
        KeyCode::Char('u') if ctrl => PageUp,
        KeyCode::Char('a') if ctrl => MarkAll,
        KeyCode::Char('w') if ctrl => CloseTab,
        KeyCode::Char('t') => NewTab,
        KeyCode::Char(']') | KeyCode::Tab => NextTab,
        KeyCode::Char('[') | KeyCode::BackTab => PrevTab,
        KeyCode::Char(c @ '1'..='9') => GoTab(c as usize - '1' as usize),
        KeyCode::Char('j') | KeyCode::Down => Down,
        KeyCode::Char('k') | KeyCode::Up => Up,
        KeyCode::Left => Left,
        KeyCode::Right => Right,
        KeyCode::Char('h') | KeyCode::Backspace => Parent,
        KeyCode::Char('l') | KeyCode::Enter => Enter,
        KeyCode::PageDown => PageDown,
        KeyCode::PageUp => PageUp,
        KeyCode::Char('g') | KeyCode::Home => Top,
        KeyCode::Char('G') | KeyCode::End => Bottom,
        KeyCode::Char('o') => Open,
        KeyCode::Char('~') => Home,
        KeyCode::Char('.') => Hidden,
        KeyCode::Char('v') => View,
        KeyCode::Char('s') => Sort,
        KeyCode::Char('S') => Reverse,
        KeyCode::Char('/') => Filter,
        KeyCode::Char(' ') => Mark,
        KeyCode::Char('y') => Yank,
        KeyCode::Char('x') => Cut,
        KeyCode::Char('p') => Paste,
        KeyCode::Char('r') => Rename,
        KeyCode::Char('a') => Create,
        KeyCode::Char('d') | KeyCode::Delete => Trash,
        KeyCode::Char('c') => CopyPath,
        KeyCode::Char('R') => Reload,
        KeyCode::Char('e') => Extract,
        KeyCode::Char('E') => Edit,
        KeyCode::Esc => Escape,
        KeyCode::Char('q') => Quit { cd: true },
        KeyCode::Char('Q') => Quit { cd: false },
        _ => return None,
    })
}

/// Line editing inside a prompt.
pub enum Edit {
    Insert(char),
    Backspace,
    Submit,
    Cancel,
}

pub fn edit(key: KeyEvent) -> Option<Edit> {
    match key.code {
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Edit::Cancel),
        KeyCode::Char(c) => Some(Edit::Insert(c)),
        KeyCode::Backspace => Some(Edit::Backspace),
        KeyCode::Enter => Some(Edit::Submit),
        KeyCode::Esc => Some(Edit::Cancel),
        _ => None,
    }
}
