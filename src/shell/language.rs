//! MILI shell language front-end.
//!
//! Lexing and parsing are intentionally independent from process execution.
//! Word fragments retain quote provenance so expansion can be implemented
//! correctly in a later phase (for example, variables inside single quotes
//! must not be expanded).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteMode {
    Unquoted,
    Single,
    Double,
    Escaped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordPart {
    pub text: String,
    pub quote: QuoteMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Word {
    pub parts: Vec<WordPart>,
}

impl Word {
    fn push(&mut self, text: impl Into<String>, quote: QuoteMode) {
        let text = text.into();
        if let Some(last) = self.parts.last_mut()
            && last.quote == quote
        {
            last.text.push_str(&text);
        } else {
            self.parts.push(WordPart { text, quote });
        }
    }

    pub fn literal(&self) -> String {
        self.parts.iter().map(|part| part.text.as_str()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Word(Word),
    Pipe,
    Bang,
    AndIf,
    OrIf,
    Semicolon,
    DoubleSemicolon,
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    Ampersand,
    HereDoc,
    HereDocStrip,
    HereDocBody(String),
    RedirectIn,
    RedirectOut,
    RedirectAppend,
    RedirectErr,
    RedirectErrToStdout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    pub offset: usize,
}

impl std::fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl std::error::Error for SyntaxError {}

fn syntax_error(message: impl Into<String>, offset: usize) -> SyntaxError {
    SyntaxError {
        message: message.into(),
        offset,
    }
}

fn command_substitution_end(chars: &[(usize, char)], start: usize) -> Result<usize, SyntaxError> {
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut index = start + 2;
    while index < chars.len() {
        let current = chars[index].1;
        if escaped {
            escaped = false;
            index += 1;
            continue;
        }
        if current as u32 == 92 && quote != Some(char::from(39)) {
            escaped = true;
            index += 1;
            continue;
        }
        if let Some(active_quote) = quote {
            if current == active_quote {
                quote = None;
            }
            index += 1;
            continue;
        }
        if current as u32 == 39 || current as u32 == 34 {
            quote = Some(current);
        } else if current == '(' {
            depth += 1;
        } else if current == ')' {
            depth -= 1;
            if depth == 0 {
                return Ok(index + 1);
            }
        }
        index += 1;
    }
    Err(syntax_error(
        "unterminated command substitution",
        chars[start].0,
    ))
}

fn backtick_substitution_end(chars: &[(usize, char)], start: usize) -> Result<usize, SyntaxError> {
    let mut escaped = false;
    let mut index = start + 1;
    while index < chars.len() {
        let current = chars[index].1;
        if escaped {
            escaped = false;
        } else if current as u32 == 92 {
            escaped = true;
        } else if current as u32 == 96 {
            return Ok(index + 1);
        }
        index += 1;
    }
    Err(syntax_error(
        "unterminated backtick substitution",
        chars[start].0,
    ))
}

pub fn lex(input: &str) -> Result<Vec<Token>, SyntaxError> {
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut tokens = Vec::new();
    let mut pending_heredocs: Vec<(String, bool)> = Vec::new();
    let mut awaiting_heredoc_delimiter = false;
    let mut awaiting_heredoc_strip = false;
    let mut i = 0;

    while i < chars.len() {
        let (offset, ch) = chars[i];
        if ch == '\n' {
            i += 1;
            if !pending_heredocs.is_empty() {
                for (delimiter, strip_tabs) in std::mem::take(&mut pending_heredocs) {
                    let mut body = String::new();
                    let mut found = false;
                    while i < chars.len() {
                        let line_start = i;
                        while i < chars.len() && chars[i].1 != '\n' {
                            i += 1;
                        }
                        let line: String = chars[line_start..i].iter().map(|(_, ch)| *ch).collect();
                        let normalized = line.strip_suffix('\r').unwrap_or(&line);
                        let comparison = if strip_tabs {
                            normalized.trim_start_matches('\t')
                        } else {
                            normalized
                        };
                        if comparison == delimiter {
                            found = true;
                            if i < chars.len() {
                                i += 1;
                            }
                            break;
                        }
                        body.push_str(if strip_tabs {
                            line.trim_start_matches('\t')
                        } else {
                            &line
                        });
                        if i < chars.len() {
                            body.push('\n');
                            i += 1;
                        }
                    }
                    if !found {
                        return Err(syntax_error(
                            format!("unterminated here-document: expected {delimiter}"),
                            offset,
                        ));
                    }
                    tokens.push(Token {
                        kind: TokenKind::HereDocBody(body),
                        offset,
                    });
                }
                tokens.push(Token {
                    kind: TokenKind::Semicolon,
                    offset,
                });
            } else {
                let needs_separator = matches!(
                    tokens.last().map(|token: &Token| &token.kind),
                    Some(TokenKind::Word(_))
                );
                if needs_separator {
                    tokens.push(Token {
                        kind: TokenKind::Semicolon,
                        offset,
                    });
                }
            }
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '#' {
            while i < chars.len() && chars[i].1 != '\n' {
                i += 1;
            }
            continue;
        }

        let operator = match ch {
            '|' if chars.get(i + 1).is_some_and(|(_, c)| *c == '|') => {
                i += 2;
                Some(TokenKind::OrIf)
            }
            '|' => {
                i += 1;
                Some(TokenKind::Pipe)
            }
            '!' if chars
                .get(i + 1)
                .is_none_or(|(_, next)| next.is_whitespace()) =>
            {
                i += 1;
                Some(TokenKind::Bang)
            }
            '&' if chars.get(i + 1).is_some_and(|(_, c)| *c == '&') => {
                i += 2;
                Some(TokenKind::AndIf)
            }
            '&' => {
                i += 1;
                Some(TokenKind::Ampersand)
            }
            ';' if chars.get(i + 1).is_some_and(|(_, c)| *c == ';') => {
                i += 2;
                Some(TokenKind::DoubleSemicolon)
            }
            ';' => {
                i += 1;
                Some(TokenKind::Semicolon)
            }
            '(' => {
                i += 1;
                Some(TokenKind::LeftParen)
            }
            ')' => {
                i += 1;
                Some(TokenKind::RightParen)
            }
            '{' => {
                i += 1;
                Some(TokenKind::LeftBrace)
            }
            '}' => {
                i += 1;
                Some(TokenKind::RightBrace)
            }
            '<' if chars.get(i + 1).is_some_and(|(_, c)| *c == '<')
                && chars.get(i + 2).is_some_and(|(_, c)| *c == '-') =>
            {
                i += 3;
                awaiting_heredoc_delimiter = true;
                awaiting_heredoc_strip = true;
                Some(TokenKind::HereDocStrip)
            }
            '<' if chars.get(i + 1).is_some_and(|(_, c)| *c == '<') => {
                i += 2;
                awaiting_heredoc_delimiter = true;
                awaiting_heredoc_strip = false;
                Some(TokenKind::HereDoc)
            }
            '<' => {
                i += 1;
                Some(TokenKind::RedirectIn)
            }
            '>' if chars.get(i + 1).is_some_and(|(_, c)| *c == '>') => {
                i += 2;
                Some(TokenKind::RedirectAppend)
            }
            '>' => {
                i += 1;
                Some(TokenKind::RedirectOut)
            }
            '2' if chars.get(i + 1).is_some_and(|(_, c)| *c == '>')
                && chars.get(i + 2).is_some_and(|(_, c)| *c == '&')
                && chars.get(i + 3).is_some_and(|(_, c)| *c == '1') =>
            {
                i += 4;
                Some(TokenKind::RedirectErrToStdout)
            }
            '2' if chars.get(i + 1).is_some_and(|(_, c)| *c == '>') => {
                i += 2;
                Some(TokenKind::RedirectErr)
            }
            _ => None,
        };
        if let Some(kind) = operator {
            tokens.push(Token { kind, offset });
            continue;
        }

        let mut word = Word::default();
        let mut consumed = false;
        while i < chars.len() {
            let (word_offset, current) = chars[i];
            if current.is_whitespace()
                || matches!(current, '|' | '&' | ';' | '(' | ')' | '<' | '>')
                || (!consumed && matches!(current, '{' | '}'))
            {
                break;
            }
            if current as u32 == 96 {
                let end = backtick_substitution_end(&chars, i)?;
                let substitution: String = chars[i..end].iter().map(|(_, ch)| ch).collect();
                word.push(substitution, QuoteMode::Unquoted);
                consumed = true;
                i = end;
                continue;
            }
            match current {
                '$' if chars.get(i + 1).is_some_and(|(_, ch)| *ch == '(') => {
                    let end = command_substitution_end(&chars, i)?;
                    let substitution: String = chars[i..end].iter().map(|(_, ch)| ch).collect();
                    word.push(substitution, QuoteMode::Unquoted);
                    consumed = true;
                    i = end;
                }
                '\'' => {
                    consumed = true;
                    i += 1;
                    let mut value = String::new();
                    let mut closed = false;
                    while i < chars.len() {
                        let c = chars[i].1;
                        i += 1;
                        if c == '\'' {
                            closed = true;
                            break;
                        }
                        value.push(c);
                    }
                    if !closed {
                        return Err(syntax_error("unterminated single quote", word_offset));
                    }
                    // Preserve an empty quoted segment: it still creates an
                    // argument even though its literal value is empty.
                    word.parts.push(WordPart {
                        text: value,
                        quote: QuoteMode::Single,
                    });
                }
                '"' => {
                    consumed = true;
                    i += 1;
                    let mut value = String::new();
                    let mut closed = false;
                    let mut emitted_segment = false;
                    while i < chars.len() {
                        let c_offset = chars[i].0;
                        let c = chars[i].1;
                        i += 1;
                        match c {
                            '"' => {
                                closed = true;
                                break;
                            }
                            '\\' => {
                                let Some((_, escaped)) = chars.get(i).copied() else {
                                    return Err(syntax_error(
                                        "trailing escape in double quote",
                                        c_offset,
                                    ));
                                };
                                if matches!(escaped, '"' | '\\' | '$' | '`' | '\n') {
                                    if !value.is_empty() {
                                        word.parts.push(WordPart {
                                            text: std::mem::take(&mut value),
                                            quote: QuoteMode::Double,
                                        });
                                        emitted_segment = true;
                                    }
                                    if escaped != '\n' {
                                        word.push(escaped.to_string(), QuoteMode::Escaped);
                                    }
                                    i += 1;
                                } else {
                                    value.push('\\');
                                }
                            }
                            _ => value.push(c),
                        }
                    }
                    if !closed {
                        return Err(syntax_error("unterminated double quote", word_offset));
                    }
                    if !value.is_empty() || !emitted_segment {
                        word.parts.push(WordPart {
                            text: value,
                            quote: QuoteMode::Double,
                        });
                    }
                }
                '\\' => {
                    consumed = true;
                    i += 1;
                    let Some((_, escaped)) = chars.get(i).copied() else {
                        return Err(syntax_error("trailing escape", word_offset));
                    };
                    if escaped != '\n' {
                        word.push(escaped.to_string(), QuoteMode::Escaped);
                    }
                    i += 1;
                }
                _ => {
                    consumed = true;
                    word.push(current.to_string(), QuoteMode::Unquoted);
                    i += 1;
                }
            }
        }
        if consumed {
            if awaiting_heredoc_delimiter {
                pending_heredocs.push((word.literal(), awaiting_heredoc_strip));
                awaiting_heredoc_delimiter = false;
                awaiting_heredoc_strip = false;
            }
            tokens.push(Token {
                kind: TokenKind::Word(word),
                offset,
            });
        } else {
            i += 1;
        }
    }

    Ok(tokens)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirection>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirection {
    pub kind: RedirectionKind,
    pub target: Word,
    pub here_doc_body: Option<String>,
    pub here_doc_expand: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectionKind {
    Stdin,
    HereDoc,
    Stdout,
    StdoutAppend,
    Stderr,
    StderrToStdout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pipeline {
    /// Ordered, typed pipeline stages.
    pub stages: Vec<PipelineStage>,
    pub negated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineStage {
    Simple(Command),
    Compound(CommandNode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionalOperator {
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndOr {
    pub first: Pipeline,
    pub rest: Vec<(ConditionalOperator, Pipeline)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandNode {
    AndOr(AndOr),
    If(IfClause),
    For(ForClause),
    While(WhileClause),
    Case(CaseClause),
    FunctionDefinition(FunctionDefinition),
    Subshell(SubshellClause),
    Group(GroupClause),
    Redirected {
        command: Box<CommandNode>,
        redirects: Vec<Redirection>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfClause {
    pub condition: Script,
    pub then_body: Script,
    pub else_body: Option<Script>,
    pub else_if: Option<Box<IfClause>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForClause {
    pub variable: String,
    pub words: Vec<Word>,
    pub implicit_positional_args: bool,
    pub body: Script,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhileClause {
    pub condition: Script,
    pub body: Script,
    pub until: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseClause {
    pub word: Word,
    pub arms: Vec<CaseArm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseArm {
    pub patterns: Vec<Word>,
    pub body: Script,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDefinition {
    pub name: String,
    pub body: Script,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubshellClause {
    pub body: Script,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupClause {
    pub body: Script,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub command: CommandNode,
    pub background: bool,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Script {
    pub items: Vec<ListItem>,
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    cursor: usize,
    eof_offset: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&TokenKind> {
        self.tokens.get(self.cursor).map(|token| &token.kind)
    }

    fn take(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.cursor).cloned()?;
        self.cursor += 1;
        Some(token)
    }

    fn error_here(&self, message: impl Into<String>) -> SyntaxError {
        let offset = self
            .tokens
            .get(self.cursor)
            .map(|token| token.offset)
            .unwrap_or(self.eof_offset);
        syntax_error(message, offset)
    }

    fn is_keyword(&self, keyword: &str) -> bool {
        matches!(
            self.peek(),
            Some(TokenKind::Word(word))
                if word.parts.len() == 1
                    && word.parts[0].quote == QuoteMode::Unquoted
                    && word.parts[0].text == keyword
        )
    }

    fn expect_keyword(&mut self, keyword: &str) -> Result<(), SyntaxError> {
        if self.is_keyword(keyword) {
            self.take();
            Ok(())
        } else {
            Err(self.error_here(format!("expected '{keyword}'")))
        }
    }

    fn skip_separators(&mut self) {
        while matches!(self.peek(), Some(TokenKind::Semicolon)) {
            self.take();
        }
    }

    fn parse_script(&mut self) -> Result<Script, SyntaxError> {
        let script = self.parse_script_until(&[])?;
        if self.peek().is_some() {
            return Err(self.error_here("unexpected closing compound-command delimiter"));
        }
        Ok(script)
    }

    fn parse_script_until(&mut self, stop_words: &[&str]) -> Result<Script, SyntaxError> {
        let mut script = Script::default();
        while self.peek().is_some() {
            if stop_words.iter().any(|word| self.is_keyword(word))
                || matches!(
                    self.peek(),
                    Some(
                        TokenKind::DoubleSemicolon | TokenKind::RightBrace | TokenKind::RightParen
                    )
                )
            {
                break;
            }
            if matches!(
                self.peek(),
                Some(
                    TokenKind::Semicolon
                        | TokenKind::DoubleSemicolon
                        | TokenKind::Ampersand
                        | TokenKind::RightBrace
                        | TokenKind::RightParen
                )
            ) {
                return Err(self.error_here("unexpected command separator"));
            }
            let start_offset = self.tokens[self.cursor].offset;
            let command = if self.is_keyword("if") {
                CommandNode::If(self.parse_if_clause()?)
            } else if self.is_keyword("for") {
                CommandNode::For(self.parse_for_clause()?)
            } else if self.is_keyword("while") || self.is_keyword("until") {
                CommandNode::While(self.parse_while_clause()?)
            } else if self.is_keyword("case") {
                CommandNode::Case(self.parse_case_clause()?)
            } else if self.is_function_definition() {
                CommandNode::FunctionDefinition(self.parse_function_definition()?)
            } else if matches!(self.peek(), Some(TokenKind::LeftParen)) {
                CommandNode::Subshell(self.parse_subshell_clause()?)
            } else if matches!(self.peek(), Some(TokenKind::LeftBrace)) {
                CommandNode::Group(self.parse_group_clause()?)
            } else {
                CommandNode::AndOr(self.parse_and_or()?)
            };
            let command = match command {
                compound @ (CommandNode::If(_)
                | CommandNode::For(_)
                | CommandNode::While(_)
                | CommandNode::Case(_)
                | CommandNode::FunctionDefinition(_)
                | CommandNode::Subshell(_)
                | CommandNode::Group(_)) => {
                    let redirects = self.parse_trailing_redirections()?;
                    if redirects.is_empty() {
                        compound
                    } else {
                        CommandNode::Redirected {
                            command: Box::new(compound),
                            redirects,
                        }
                    }
                }
                other => other,
            };
            let command = match command {
                CommandNode::If(clause) if matches!(self.peek(), Some(TokenKind::Pipe)) => {
                    CommandNode::AndOr(self.parse_and_or_from_compound(CommandNode::If(clause))?)
                }
                CommandNode::For(clause) if matches!(self.peek(), Some(TokenKind::Pipe)) => {
                    CommandNode::AndOr(self.parse_and_or_from_compound(CommandNode::For(clause))?)
                }
                CommandNode::While(clause) if matches!(self.peek(), Some(TokenKind::Pipe)) => {
                    CommandNode::AndOr(self.parse_and_or_from_compound(CommandNode::While(clause))?)
                }
                CommandNode::Case(clause) if matches!(self.peek(), Some(TokenKind::Pipe)) => {
                    CommandNode::AndOr(self.parse_and_or_from_compound(CommandNode::Case(clause))?)
                }
                CommandNode::Subshell(clause) if matches!(self.peek(), Some(TokenKind::Pipe)) => {
                    CommandNode::AndOr(
                        self.parse_and_or_from_compound(CommandNode::Subshell(clause))?,
                    )
                }
                CommandNode::Group(group) if matches!(self.peek(), Some(TokenKind::Pipe)) => {
                    CommandNode::AndOr(self.parse_and_or_from_compound(CommandNode::Group(group))?)
                }
                CommandNode::FunctionDefinition(function)
                    if matches!(self.peek(), Some(TokenKind::Pipe)) =>
                {
                    CommandNode::AndOr(
                        self.parse_and_or_from_compound(CommandNode::FunctionDefinition(function))?,
                    )
                }
                redirected @ CommandNode::Redirected { .. }
                    if matches!(self.peek(), Some(TokenKind::Pipe)) =>
                {
                    CommandNode::AndOr(self.parse_and_or_from_compound(redirected)?)
                }
                other => other,
            };
            let end_offset = self
                .tokens
                .get(self.cursor)
                .map(|token| token.offset)
                .unwrap_or(self.eof_offset);
            let source = self
                .source
                .get(start_offset..end_offset)
                .unwrap_or_default()
                .trim()
                .to_owned();
            let background = match self.peek() {
                Some(TokenKind::Ampersand) => {
                    self.take();
                    true
                }
                Some(TokenKind::Semicolon) => {
                    self.take();
                    false
                }
                Some(TokenKind::DoubleSemicolon | TokenKind::RightParen) => false,
                None => false,
                _ => return Err(self.error_here("expected ';', '&', or end of input")),
            };
            script.items.push(ListItem {
                command,
                background,
                source,
            });
        }
        Ok(script)
    }

    fn parse_for_clause(&mut self) -> Result<ForClause, SyntaxError> {
        self.expect_keyword("for")?;
        self.skip_separators();

        let Some(Token {
            kind: TokenKind::Word(variable_word),
            offset,
        }) = self.take()
        else {
            return Err(self.error_here("expected a variable name after 'for'"));
        };
        let variable = variable_word.literal();
        if variable_word.parts.len() != 1
            || variable_word.parts[0].quote != QuoteMode::Unquoted
            || variable.is_empty()
            || !variable.chars().enumerate().all(|(index, ch)| {
                ch == '_' || ch.is_ascii_alphanumeric() && (index > 0 || !ch.is_ascii_digit())
            })
        {
            return Err(syntax_error("invalid for-loop variable name", offset));
        }

        self.skip_separators();
        let implicit_positional_args = self.is_keyword("do");
        let mut words = Vec::new();
        if !implicit_positional_args {
            if !self.is_keyword("in") {
                return Err(self.error_here(
                    "expected 'in' with a word list, or 'do' to iterate positional arguments",
                ));
            }
            self.take();
            while !matches!(self.peek(), Some(TokenKind::Semicolon)) && self.peek().is_some() {
                match self.take() {
                    Some(Token {
                        kind: TokenKind::Word(word),
                        ..
                    }) => words.push(word),
                    Some(token) => {
                        return Err(syntax_error(
                            "expected words before 'do' in for loop",
                            token.offset,
                        ));
                    }
                    None => break,
                }
            }
            if !matches!(self.peek(), Some(TokenKind::Semicolon)) {
                return Err(self.error_here("expected ';' or newline before 'do'"));
            }
            self.skip_separators();
        }
        self.expect_keyword("do")?;
        self.skip_separators();
        let body = self.parse_script_until(&["done"])?;
        self.expect_keyword("done")?;

        Ok(ForClause {
            variable,
            words,
            implicit_positional_args,
            body,
        })
    }

    fn parse_while_clause(&mut self) -> Result<WhileClause, SyntaxError> {
        let until = self.is_keyword("until");
        if until {
            self.expect_keyword("until")?;
        } else {
            self.expect_keyword("while")?;
        }
        self.skip_separators();
        let condition = self.parse_script_until(&["do"])?;
        if condition.items.is_empty() {
            return Err(self.error_here("expected a condition before 'do'"));
        }
        self.expect_keyword("do")?;
        self.skip_separators();
        let body = self.parse_script_until(&["done"])?;
        self.expect_keyword("done")?;
        Ok(WhileClause {
            condition,
            body,
            until,
        })
    }

    fn is_function_definition(&self) -> bool {
        matches!(
            self.tokens.get(self.cursor..self.cursor + 4),
            Some([
                Token {
                    kind: TokenKind::Word(_),
                    ..
                },
                Token {
                    kind: TokenKind::LeftParen,
                    ..
                },
                Token {
                    kind: TokenKind::RightParen,
                    ..
                },
                Token {
                    kind: TokenKind::LeftBrace,
                    ..
                },
            ])
        )
    }

    fn parse_group_clause(&mut self) -> Result<GroupClause, SyntaxError> {
        self.take();
        self.skip_separators();
        let body = self.parse_script_until(&[])?;
        if !matches!(self.peek(), Some(TokenKind::RightBrace)) {
            return Err(self.error_here("expected '}' after command group"));
        }
        self.take();
        Ok(GroupClause { body })
    }

    fn parse_subshell_clause(&mut self) -> Result<SubshellClause, SyntaxError> {
        let opening = self.take().expect("peeked opening parenthesis exists");
        self.skip_separators();
        let body_start = self
            .tokens
            .get(self.cursor)
            .map(|token| token.offset)
            .unwrap_or(self.eof_offset);
        let body = self.parse_script_until(&[])?;
        let Some(Token {
            kind: TokenKind::RightParen,
            offset: body_end,
        }) = self.tokens.get(self.cursor).cloned()
        else {
            return Err(syntax_error(
                "expected ')' after subshell body",
                opening.offset,
            ));
        };
        let source = self
            .source
            .get(body_start..body_end)
            .unwrap_or_default()
            .trim()
            .to_owned();
        self.take();
        Ok(SubshellClause { body, source })
    }

    fn parse_function_definition(&mut self) -> Result<FunctionDefinition, SyntaxError> {
        let Some(Token {
            kind: TokenKind::Word(name),
            offset,
        }) = self.take()
        else {
            return Err(self.error_here("expected a function name"));
        };
        let name = name.literal();
        if name.is_empty()
            || !name.chars().enumerate().all(|(index, ch)| {
                ch == '_' || ch.is_ascii_alphanumeric() && (index > 0 || !ch.is_ascii_digit())
            })
        {
            return Err(syntax_error("invalid function name", offset));
        }
        if !matches!(self.peek(), Some(TokenKind::LeftParen)) {
            return Err(self.error_here("expected '(' after function name"));
        }
        self.take();
        if !matches!(self.peek(), Some(TokenKind::RightParen)) {
            return Err(self.error_here("expected ')' after function name"));
        }
        self.take();
        if !matches!(self.peek(), Some(TokenKind::LeftBrace)) {
            return Err(self.error_here("expected '{' before function body"));
        }
        self.take();
        self.skip_separators();
        let body = self.parse_script_until(&[])?;
        if !matches!(self.peek(), Some(TokenKind::RightBrace)) {
            return Err(self.error_here("expected '}' after function body"));
        }
        self.take();
        Ok(FunctionDefinition { name, body })
    }

    fn parse_case_clause(&mut self) -> Result<CaseClause, SyntaxError> {
        self.expect_keyword("case")?;
        let Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) = self.take()
        else {
            return Err(self.error_here("expected a word after 'case'"));
        };
        self.skip_separators();
        self.expect_keyword("in")?;
        self.skip_separators();

        let mut arms = Vec::new();
        while !self.is_keyword("esac") && self.peek().is_some() {
            let mut patterns = Vec::new();
            loop {
                let Some(Token {
                    kind: TokenKind::Word(pattern),
                    ..
                }) = self.take()
                else {
                    return Err(self.error_here("expected a case pattern"));
                };
                patterns.push(pattern);
                if matches!(self.peek(), Some(TokenKind::Pipe)) {
                    self.take();
                    continue;
                }
                break;
            }
            if !matches!(self.peek(), Some(TokenKind::RightParen)) {
                return Err(self.error_here("expected ')' after case patterns"));
            }
            self.take();
            self.skip_separators();
            let body = self.parse_script_until(&["esac"])?;
            arms.push(CaseArm { patterns, body });
            if matches!(self.peek(), Some(TokenKind::DoubleSemicolon)) {
                self.take();
                self.skip_separators();
            } else if !self.is_keyword("esac") {
                return Err(self.error_here("expected ';;' or 'esac' after case arm"));
            }
        }
        self.expect_keyword("esac")?;
        if arms.is_empty() {
            return Err(self.error_here("expected at least one case arm"));
        }
        Ok(CaseClause { word, arms })
    }

    fn parse_if_clause(&mut self) -> Result<IfClause, SyntaxError> {
        self.expect_keyword("if")?;
        self.parse_if_tail()
    }

    fn parse_if_tail(&mut self) -> Result<IfClause, SyntaxError> {
        self.skip_separators();
        let condition = self.parse_script_until(&["then"])?;
        if condition.items.is_empty() {
            return Err(self.error_here("expected a condition before 'then'"));
        }
        self.expect_keyword("then")?;
        self.skip_separators();
        let then_body = self.parse_script_until(&["elif", "else", "fi"])?;

        let mut else_body = None;
        let mut else_if = None;
        if self.is_keyword("elif") {
            self.take();
            else_if = Some(Box::new(self.parse_if_tail()?));
            return Ok(IfClause {
                condition,
                then_body,
                else_body,
                else_if,
            });
        } else if self.is_keyword("else") {
            self.take();
            self.skip_separators();
            else_body = Some(self.parse_script_until(&["fi"])?);
        }
        self.expect_keyword("fi")?;

        Ok(IfClause {
            condition,
            then_body,
            else_body,
            else_if,
        })
    }

    fn parse_and_or(&mut self) -> Result<AndOr, SyntaxError> {
        let first = self.parse_pipeline()?;
        self.parse_and_or_tail(first)
    }

    fn parse_and_or_from_compound(&mut self, node: CommandNode) -> Result<AndOr, SyntaxError> {
        let first = self.parse_pipeline_from_stage(PipelineStage::Compound(node), false)?;
        self.parse_and_or_tail(first)
    }

    fn parse_and_or_tail(&mut self, first: Pipeline) -> Result<AndOr, SyntaxError> {
        let mut rest = Vec::new();
        loop {
            let operator = match self.peek() {
                Some(TokenKind::AndIf) => ConditionalOperator::And,
                Some(TokenKind::OrIf) => ConditionalOperator::Or,
                _ => break,
            };
            self.take();
            rest.push((operator, self.parse_pipeline()?));
        }
        Ok(AndOr { first, rest })
    }

    fn parse_pipeline(&mut self) -> Result<Pipeline, SyntaxError> {
        let negated = matches!(self.peek(), Some(TokenKind::Bang));
        if negated {
            self.take();
        }
        let first = self.parse_pipeline_stage()?;
        self.parse_pipeline_from_stage(first, negated)
    }

    fn parse_pipeline_from_stage(
        &mut self,
        first: PipelineStage,
        negated: bool,
    ) -> Result<Pipeline, SyntaxError> {
        let mut stages = vec![first];
        while matches!(self.peek(), Some(TokenKind::Pipe)) {
            self.take();
            stages.push(self.parse_pipeline_stage()?);
        }
        Ok(Pipeline { stages, negated })
    }

    fn parse_pipeline_stage(&mut self) -> Result<PipelineStage, SyntaxError> {
        let compound = if self.is_keyword("if") {
            Some(CommandNode::If(self.parse_if_clause()?))
        } else if self.is_keyword("for") {
            Some(CommandNode::For(self.parse_for_clause()?))
        } else if self.is_keyword("while") || self.is_keyword("until") {
            Some(CommandNode::While(self.parse_while_clause()?))
        } else if self.is_keyword("case") {
            Some(CommandNode::Case(self.parse_case_clause()?))
        } else if self.is_function_definition() {
            Some(CommandNode::FunctionDefinition(
                self.parse_function_definition()?,
            ))
        } else if matches!(self.peek(), Some(TokenKind::LeftParen)) {
            Some(CommandNode::Subshell(self.parse_subshell_clause()?))
        } else if matches!(self.peek(), Some(TokenKind::LeftBrace)) {
            Some(CommandNode::Group(self.parse_group_clause()?))
        } else {
            None
        };
        if let Some(node) = compound {
            let redirects = self.parse_trailing_redirections()?;
            let node = if redirects.is_empty() {
                node
            } else {
                CommandNode::Redirected {
                    command: Box::new(node),
                    redirects,
                }
            };
            Ok(PipelineStage::Compound(node))
        } else {
            Ok(PipelineStage::Simple(self.parse_command()?))
        }
    }

    fn parse_trailing_redirections(&mut self) -> Result<Vec<Redirection>, SyntaxError> {
        if !matches!(
            self.peek(),
            Some(
                TokenKind::HereDoc
                    | TokenKind::HereDocStrip
                    | TokenKind::RedirectErrToStdout
                    | TokenKind::RedirectIn
                    | TokenKind::RedirectOut
                    | TokenKind::RedirectAppend
                    | TokenKind::RedirectErr
            )
        ) {
            return Ok(Vec::new());
        }
        let command = self.parse_command()?;
        if !command.words.is_empty() {
            return Err(self.error_here("unexpected word after compound command redirection"));
        }
        Ok(command.redirects)
    }

    fn parse_command(&mut self) -> Result<Command, SyntaxError> {
        let command_start = self
            .tokens
            .get(self.cursor)
            .map(|token| token.offset)
            .unwrap_or(self.eof_offset);
        let mut words = Vec::new();
        let mut redirects = Vec::new();
        loop {
            match self.peek() {
                Some(TokenKind::Word(_)) => {
                    if let Some(Token {
                        kind: TokenKind::Word(word),
                        ..
                    }) = self.take()
                    {
                        words.push(word);
                    }
                }
                Some(TokenKind::HereDoc | TokenKind::HereDocStrip) => {
                    let token = self.take().expect("peeked token exists");
                    let Some(Token {
                        kind: TokenKind::Word(target),
                        ..
                    }) = self.take()
                    else {
                        return Err(syntax_error(
                            "expected a delimiter after here-document operator",
                            token.offset,
                        ));
                    };
                    let here_doc_expand = target
                        .parts
                        .iter()
                        .all(|part| part.quote == QuoteMode::Unquoted);
                    redirects.push(Redirection {
                        kind: RedirectionKind::HereDoc,
                        target,
                        here_doc_body: None,
                        here_doc_expand,
                    });
                }
                Some(TokenKind::HereDocBody(_)) => {
                    let token = self.take().expect("peeked token exists");
                    let Some(redirect) = redirects.iter_mut().find(|redirect| {
                        redirect.kind == RedirectionKind::HereDoc
                            && redirect.here_doc_body.is_none()
                    }) else {
                        return Err(syntax_error("unexpected here-document body", token.offset));
                    };
                    let TokenKind::HereDocBody(body) = token.kind else {
                        unreachable!()
                    };
                    redirect.here_doc_body = Some(body);
                }
                Some(TokenKind::RedirectErrToStdout) => {
                    self.take();
                    redirects.push(Redirection {
                        kind: RedirectionKind::StderrToStdout,
                        target: Word::default(),
                        here_doc_body: None,
                        here_doc_expand: false,
                    });
                }
                Some(TokenKind::RedirectIn)
                | Some(TokenKind::RedirectOut)
                | Some(TokenKind::RedirectAppend)
                | Some(TokenKind::RedirectErr) => {
                    let token = self.take().expect("peeked token exists");
                    let kind = match token.kind {
                        TokenKind::RedirectIn => RedirectionKind::Stdin,
                        TokenKind::RedirectOut => RedirectionKind::Stdout,
                        TokenKind::RedirectAppend => RedirectionKind::StdoutAppend,
                        TokenKind::RedirectErr => RedirectionKind::Stderr,
                        _ => unreachable!(),
                    };
                    let Some(Token {
                        kind: TokenKind::Word(target),
                        ..
                    }) = self.take()
                    else {
                        return Err(syntax_error(
                            "expected a filename after redirection",
                            token.offset,
                        ));
                    };
                    redirects.push(Redirection {
                        kind,
                        target,
                        here_doc_body: None,
                        here_doc_expand: false,
                    });
                }
                _ => break,
            }
        }
        if words.is_empty() && redirects.is_empty() {
            return Err(self.error_here("expected a command"));
        }
        let command_end = self
            .tokens
            .get(self.cursor)
            .map(|token| token.offset)
            .unwrap_or(self.eof_offset);
        let source = self
            .source
            .get(command_start..command_end)
            .unwrap_or_default()
            .trim()
            .to_owned();
        Ok(Command {
            words,
            redirects,
            source,
        })
    }
}

pub fn parse(input: &str) -> Result<Script, SyntaxError> {
    let tokens = lex(input)?;
    if tokens.is_empty() {
        return Ok(Script::default());
    }
    Parser {
        source: input,
        tokens,
        cursor: 0,
        eof_offset: input.len(),
    }
    .parse_script()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple_stage(pipeline: &Pipeline, index: usize) -> &Command {
        let PipelineStage::Simple(command) = &pipeline.stages[index] else {
            panic!("expected simple pipeline stage at index {index}");
        };
        command
    }

    fn and_or(item: &ListItem) -> &AndOr {
        let CommandNode::AndOr(command) = &item.command else {
            panic!("expected a simple command list");
        };
        command
    }

    fn word(value: &str) -> Word {
        Word {
            parts: vec![WordPart {
                text: value.into(),
                quote: QuoteMode::Unquoted,
            }],
        }
    }

    #[test]
    fn lexer_preserves_quoted_spaces_and_empty_arguments() {
        let tokens = lex("echo 'hello world' \"\" plain\\ value").unwrap();
        let words: Vec<_> = tokens
            .into_iter()
            .map(|token| match token.kind {
                TokenKind::Word(word) => word.literal(),
                other => panic!("unexpected token: {other:?}"),
            })
            .collect();
        assert_eq!(words, ["echo", "hello world", "", "plain value"]);
    }

    #[test]
    fn lexer_retains_quote_provenance_for_future_expansion() {
        let tokens = lex("echo $HOME '$HOME' \"$HOME\" \\$HOME").unwrap();
        let words: Vec<_> = tokens
            .into_iter()
            .map(|token| match token.kind {
                TokenKind::Word(word) => word,
                other => panic!("unexpected token: {other:?}"),
            })
            .collect();

        assert_eq!(words[1].parts[0].quote, QuoteMode::Unquoted);
        assert_eq!(words[2].parts[0].quote, QuoteMode::Single);
        assert_eq!(words[3].parts[0].quote, QuoteMode::Double);
        assert_eq!(words[4].parts[0].quote, QuoteMode::Escaped);

        let mixed = lex("echo \"prefix\\$HOME-suffix\"").unwrap();
        let TokenKind::Word(mixed_word) = &mixed[1].kind else {
            panic!("expected word token");
        };
        assert_eq!(mixed_word.literal(), "prefix$HOME-suffix");
        assert_eq!(
            mixed_word
                .parts
                .iter()
                .map(|part| part.quote)
                .collect::<Vec<_>>(),
            [QuoteMode::Double, QuoteMode::Escaped, QuoteMode::Double]
        );
    }

    #[test]
    fn lexer_recognizes_shell_operators() {
        let tokens = lex("a | b && c || d ; e & >out >>log <in 2>err 2>&1").unwrap();
        let kinds: Vec<_> = tokens.into_iter().map(|token| token.kind).collect();
        assert_eq!(
            kinds,
            [
                TokenKind::Word(word("a")),
                TokenKind::Pipe,
                TokenKind::Word(word("b")),
                TokenKind::AndIf,
                TokenKind::Word(word("c")),
                TokenKind::OrIf,
                TokenKind::Word(word("d")),
                TokenKind::Semicolon,
                TokenKind::Word(word("e")),
                TokenKind::Ampersand,
                TokenKind::RedirectOut,
                TokenKind::Word(word("out")),
                TokenKind::RedirectAppend,
                TokenKind::Word(word("log")),
                TokenKind::RedirectIn,
                TokenKind::Word(word("in")),
                TokenKind::RedirectErr,
                TokenKind::Word(word("err")),
                TokenKind::RedirectErrToStdout,
            ]
        );
    }

    #[test]
    fn lexer_keeps_command_substitutions_as_single_word_fragments() {
        let tokens = lex("echo $(printf 'hello world' | tr a-z A-Z)").unwrap();
        let words = tokens
            .into_iter()
            .map(|token| match token.kind {
                TokenKind::Word(word) => word.literal(),
                other => panic!("unexpected token: {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(words, ["echo", "$(printf 'hello world' | tr a-z A-Z)"]);
        assert!(lex("echo $(printf unfinished").is_err());
        let tick = char::from(96);
        let input = format!("echo {tick}printf legacy substitution{tick}");
        let tokens = lex(&input).unwrap();
        let TokenKind::Word(word) = &tokens[1].kind else {
            panic!("expected word token");
        };
        assert_eq!(word.literal(), input.split_once(' ').unwrap().1);
    }

    #[test]
    fn lexer_reports_unterminated_quotes_and_escapes() {
        assert!(
            lex("echo 'oops")
                .unwrap_err()
                .message
                .contains("single quote")
        );
        assert!(
            lex("echo \"oops")
                .unwrap_err()
                .message
                .contains("double quote")
        );
        assert!(
            lex("echo trailing\\")
                .unwrap_err()
                .message
                .contains("escape")
        );
    }

    #[test]
    fn lexer_and_parser_capture_here_document_bodies() {
        let script = parse("cat <<EOF\nhello\nworld\nEOF\n").unwrap();
        let CommandNode::AndOr(command) = &script.items[0].command else {
            panic!("expected command");
        };
        let redirect = &simple_stage(&command.first, 0).redirects[0];
        assert_eq!(redirect.kind, RedirectionKind::HereDoc);
        assert_eq!(redirect.here_doc_body.as_deref(), Some("hello\nworld\n"));
        assert!(parse("cat <<EOF\nmissing terminator\n").is_err());
    }

    #[test]
    fn here_document_strip_operator_removes_leading_tabs_from_body_and_delimiter() {
        let script = parse("cat <<-EOF\n\tfirst\n\tsecond\n\tEOF\n").unwrap();
        let CommandNode::AndOr(command) = &script.items[0].command else {
            panic!("expected command");
        };
        assert_eq!(
            simple_stage(&command.first, 0).redirects[0]
                .here_doc_body
                .as_deref(),
            Some("first\nsecond\n")
        );
    }

    #[test]
    fn parser_builds_pipeline_and_redirections() {
        let script = parse("cat <input | grep hello >output").unwrap();
        assert_eq!(script.items.len(), 1);
        let pipeline = &and_or(&script.items[0]).first;
        assert_eq!(pipeline.stages.len(), 2);
        assert_eq!(simple_stage(pipeline, 0).source, "cat <input");
        assert_eq!(simple_stage(pipeline, 1).source, "grep hello >output");
        assert_eq!(simple_stage(pipeline, 0).words[0].literal(), "cat");
        assert_eq!(
            simple_stage(pipeline, 0).redirects[0].kind,
            RedirectionKind::Stdin
        );
        assert_eq!(simple_stage(pipeline, 1).words[0].literal(), "grep");
        assert_eq!(simple_stage(pipeline, 1).words[1].literal(), "hello");
        assert_eq!(
            simple_stage(pipeline, 1).redirects[0].target.literal(),
            "output"
        );
    }

    #[test]
    fn parser_builds_typed_compound_pipeline_stages() {
        let cases = [
            ("if true; then echo yes; fi | cat", 0),
            ("for item in alpha beta; do echo $item; done | wc -l", 1),
            ("{ echo grouped; } | cat", 2),
            ("(echo isolated) | cat", 3),
            ("greet() { echo hello; } | cat", 4),
        ];
        for (source, expected) in cases {
            let parsed = parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
            let CommandNode::AndOr(and_or) = &parsed.items[0].command else {
                panic!("expected pipeline for {source}");
            };
            assert_eq!(and_or.first.stages.len(), 2, "{source}");
            match (&and_or.first.stages[0], expected) {
                (PipelineStage::Compound(CommandNode::If(_)), 0)
                | (PipelineStage::Compound(CommandNode::For(_)), 1)
                | (PipelineStage::Compound(CommandNode::Group(_)), 2)
                | (PipelineStage::Compound(CommandNode::Subshell(_)), 3)
                | (PipelineStage::Compound(CommandNode::FunctionDefinition(_)), 4) => {}
                _ => panic!(
                    "unexpected first stage for {source}: {:?}",
                    and_or.first.stages[0]
                ),
            }
            assert!(matches!(and_or.first.stages[1], PipelineStage::Simple(_)));
        }
    }

    #[test]
    fn parser_attaches_redirections_to_compound_commands_and_pipeline_stages() {
        let script = parse("if true; then echo yes; fi >output | cat").unwrap();
        let PipelineStage::Compound(CommandNode::Redirected { command, redirects }) =
            &and_or(&script.items[0]).first.stages[0]
        else {
            panic!("expected redirected compound pipeline stage");
        };
        assert!(matches!(command.as_ref(), CommandNode::If(_)));
        assert_eq!(redirects.len(), 1);
        assert_eq!(redirects[0].kind, RedirectionKind::Stdout);
        assert_eq!(redirects[0].target.literal(), "output");

        let script = parse("{ echo yes; } 2>errors").unwrap();
        let CommandNode::Redirected { command, redirects } = &script.items[0].command else {
            panic!("expected redirected compound command");
        };
        assert!(matches!(command.as_ref(), CommandNode::Group(_)));
        assert_eq!(redirects[0].kind, RedirectionKind::Stderr);
    }

    #[test]
    fn parser_respects_conditional_precedence_and_background() {
        let script = parse("build && test || notify &").unwrap();
        let item = &script.items[0];
        assert!(item.background);
        assert_eq!(item.source, "build && test || notify");
        assert_eq!(and_or(item).rest.len(), 2);
        assert_eq!(and_or(item).rest[0].0, ConditionalOperator::And);
        assert_eq!(and_or(item).rest[1].0, ConditionalOperator::Or);
    }

    #[test]
    fn parser_supports_pipeline_negation_without_splitting_bang_inside_words() {
        let script = parse("! false | cat; echo bang!word").unwrap();
        let pipeline = &and_or(&script.items[0]).first;
        assert!(pipeline.negated);
        assert_eq!(pipeline.stages.len(), 2);
        assert_eq!(
            simple_stage(&and_or(&script.items[1]).first, 0).words[1].literal(),
            "bang!word"
        );
        assert!(parse("!").is_err());
    }

    #[test]
    fn parser_builds_if_elif_else_and_nested_if_nodes() {
        let script = parse(
            "if false; then echo no; elif true; then if true; then echo nested; fi; else echo fallback; fi",
        )
        .unwrap();
        let CommandNode::If(clause) = &script.items[0].command else {
            panic!("expected an if clause");
        };
        assert_eq!(clause.condition.items.len(), 1);
        assert_eq!(clause.then_body.items.len(), 1);
        let elif = clause.else_if.as_ref().expect("expected elif branch");
        assert_eq!(elif.condition.items.len(), 1);
        let CommandNode::If(_) = &elif.then_body.items[0].command else {
            panic!("expected nested if clause");
        };
        assert!(clause.else_body.is_none());
    }

    #[test]
    fn parser_rejects_missing_if_condition_and_closing_fi() {
        assert!(parse("if; then true; fi").is_err());
        assert!(parse("if true; then echo yes").is_err());
        assert!(parse("if true; then echo yes; else echo no").is_err());
    }

    #[test]
    fn parser_accepts_multiline_if_and_preserves_quoted_keywords() {
        let script =
            parse("if true\nthen\n  echo 'else fi then'\nelse\n  echo fallback\nfi").unwrap();
        let CommandNode::If(clause) = &script.items[0].command else {
            panic!("expected an if clause");
        };
        assert_eq!(clause.then_body.items.len(), 1);
        assert_eq!(clause.else_body.as_ref().unwrap().items.len(), 1);

        let quoted = parse("echo 'if'").unwrap();
        assert!(matches!(quoted.items[0].command, CommandNode::AndOr(_)));
    }

    #[test]
    fn parser_builds_brace_command_groups() {
        let script = parse("{ echo first; echo second; }").unwrap();
        let CommandNode::Group(group) = &script.items[0].command else {
            panic!("expected group");
        };
        assert_eq!(group.body.items.len(), 2);
        assert!(parse("{ echo missing-close;").is_err());
    }

    #[test]
    fn parser_builds_nested_subshell_groups() {
        let script = parse("(echo outer; (echo inner))").unwrap();
        let CommandNode::Subshell(clause) = &script.items[0].command else {
            panic!("expected subshell");
        };
        assert_eq!(clause.body.items.len(), 2);
        assert!(clause.source.contains("echo outer"));
        assert!(parse("(echo missing-close").is_err());
    }

    #[test]
    fn parser_builds_function_definition_with_compound_body() {
        let script = parse("greet() { echo hello; if true; then echo world; fi; }").unwrap();
        let CommandNode::FunctionDefinition(function) = &script.items[0].command else {
            panic!("expected function definition");
        };
        assert_eq!(function.name, "greet");
        assert_eq!(function.body.items.len(), 2);
        assert!(parse("9bad() { true; }").is_err());
        assert!(parse("greet() { echo missing-close;").is_err());
    }

    #[test]
    fn parser_builds_case_arms_with_alternative_patterns() {
        let script = parse(
            "case $kind in\n text|plain) echo text ;;\n json) echo json ;;\n *) echo other\n esac",
        )
        .unwrap();
        let CommandNode::Case(clause) = &script.items[0].command else {
            panic!("expected case clause");
        };
        assert_eq!(clause.arms.len(), 3);
        assert_eq!(
            clause.arms[0]
                .patterns
                .iter()
                .map(Word::literal)
                .collect::<Vec<_>>(),
            ["text", "plain"]
        );
        assert_eq!(clause.arms[2].patterns[0].literal(), "*");
        assert!(parse("case value in text) echo missing-esac").is_err());
    }

    #[test]
    fn parser_builds_until_loop() {
        let script = parse("until test -e ready; do echo waiting; done").unwrap();
        let CommandNode::While(clause) = &script.items[0].command else {
            panic!("expected until clause");
        };
        assert!(clause.until);
        assert_eq!(clause.body.items.len(), 1);
    }

    #[test]
    fn parser_supports_implicit_positional_for_loop() {
        let script = parse("for item; do echo $item; done").unwrap();
        let CommandNode::For(clause) = &script.items[0].command else {
            panic!("expected for clause");
        };
        assert!(clause.implicit_positional_args);
        assert!(clause.words.is_empty());
    }

    #[test]
    fn parser_builds_while_loop_with_multiline_condition_and_body() {
        let script = parse("while test $count -lt 3; do\n echo tick\n done").unwrap();
        let CommandNode::While(clause) = &script.items[0].command else {
            panic!("expected while clause");
        };
        assert_eq!(clause.condition.items.len(), 1);
        assert_eq!(clause.body.items.len(), 1);
        assert!(parse("while; do echo no; done").is_err());
        assert!(parse("while true; do echo missing-done").is_err());
    }

    #[test]
    fn parser_builds_for_loop_with_explicit_word_list_and_nested_body() {
        let script =
            parse("for item in alpha beta; do if true; then echo $item; fi; done").unwrap();
        let CommandNode::For(clause) = &script.items[0].command else {
            panic!("expected a for clause");
        };
        assert_eq!(clause.variable, "item");
        assert_eq!(
            clause.words.iter().map(Word::literal).collect::<Vec<_>>(),
            ["alpha", "beta"]
        );
        assert!(matches!(clause.body.items[0].command, CommandNode::If(_)));
    }

    #[test]
    fn parser_rejects_invalid_for_loop_headers() {
        assert!(parse("for 2item in a; do echo ok; done").is_err());
        assert!(parse("for item a b; do echo ok; done").is_err());
        assert!(parse("for item in a; do echo ok").is_err());
    }

    #[test]
    fn parser_accepts_multiple_commands_and_trailing_separator() {
        let script = parse("pwd; echo done;").unwrap();
        assert_eq!(script.items.len(), 2);
    }

    #[test]
    fn lexer_and_parser_never_panic_on_deterministic_malformed_input_corpus() {
        let alphabet = [
            'a', 'b', ' ', '\n', '|', '&', ';', '(', ')', '{', '}', '<', '>', '\'', '"', '\\', '$',
            '!', '2', '*', '?', '[', ']', 'é', 'س',
        ];
        let mut seed = 0x9e37_79b9_u32;
        for case in 0..2048_usize {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let length = (seed as usize ^ case) % 64;
            let mut input = String::with_capacity(length);
            for _ in 0..length {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                input.push(alphabet[(seed as usize) % alphabet.len()]);
            }
            let result = std::panic::catch_unwind(|| parse(&input));
            assert!(result.is_ok(), "lexer/parser panicked for input: {input:?}");
        }
    }

    #[test]
    fn parser_rejects_incomplete_syntax_at_eof_offset() {
        for input in ["| echo", "echo |", "echo &&", "echo >"] {
            let error = parse(input).unwrap_err();
            assert!(error.offset <= input.len());
        }
        assert_eq!(parse("echo |").unwrap_err().offset, "echo |".len());
    }

    #[test]
    fn parser_treats_newlines_as_command_separators_and_backslash_newline_as_continuation() {
        let script = parse("echo one\necho two\n\necho three").unwrap();
        assert_eq!(script.items.len(), 3);
        let continued = parse("echo one\\\necho two").unwrap();
        assert_eq!(continued.items.len(), 1);
        assert_eq!(
            simple_stage(&and_or(&continued.items[0]).first, 0)
                .words
                .iter()
                .map(Word::literal)
                .collect::<Vec<_>>(),
            ["echo", "oneecho", "two"]
        );
    }

    #[test]
    fn parser_handles_comments_and_empty_input() {
        assert!(parse("").unwrap().items.is_empty());
        assert_eq!(parse("echo ok # comment").unwrap().items.len(), 1);
    }
}
