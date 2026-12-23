use super::*;

#[derive(Debug, Clone)]
pub(super) enum Token {
    Var(String),
    Number(f64),
    Text(String),
    /// A bare name: `DRAW_TYPE`, `active`, `vs`, `cursor_showing`. 3DMigoto
    /// reads these from the same store as `$variables`, so the parser looks the
    /// name up there and only stays undecided when nothing defines it.
    Word(String),
    Op(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Number(f64),
    Text(String),
}

impl Value {
    fn truthy(&self) -> bool {
        match self {
            Value::Number(number) => *number != 0.0,
            Value::Text(text) => !text.is_empty() && text != "0",
        }
    }

    fn as_text(&self) -> String {
        match self {
            Value::Number(number) => number.to_string(),
            Value::Text(text) => text.clone(),
        }
    }
}

pub(super) fn tokenize(expr: &str) -> Vec<Token> {
    let chars: Vec<char> = expr.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;

    while index < chars.len() {
        let current = chars[index];

        if current.is_whitespace() || current == ',' {
            index += 1;
            continue;
        }

        if current == '$' {
            index += 1;
            let start = index;
            while index < chars.len()
                && !chars[index].is_whitespace()
                && !"()!<>=&|,".contains(chars[index])
            {
                index += 1;
            }
            let raw: String = chars[start..index].iter().collect();
            let name = raw
                .rsplit('\\')
                .next()
                .unwrap_or(&raw)
                .trim()
                .to_ascii_lowercase();
            tokens.push(Token::Var(name));
            continue;
        }

        if current == '"' || current == '\'' {
            index += 1;
            let start = index;
            while index < chars.len() && chars[index] != current {
                index += 1;
            }
            tokens.push(Token::Text(chars[start..index].iter().collect()));
            index += 1;
            continue;
        }

        if current == '(' || current == ')' {
            tokens.push(Token::Op(current.to_string()));
            index += 1;
            continue;
        }

        if "!<>=&|".contains(current) {
            let pair: String = chars[index..(index + 2).min(chars.len())].iter().collect();
            let two = ["==", "!=", ">=", "<=", "&&", "||"];
            if two.contains(&pair.as_str()) {
                tokens.push(Token::Op(pair));
                index += 2;
                continue;
            }
            if current == '&' || current == '|' {
                tokens.push(Token::Op(
                    if current == '&' { "&&" } else { "||" }.to_string(),
                ));
            } else {
                tokens.push(Token::Op(current.to_string()));
            }
            index += 1;
            continue;
        }

        let start = index;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && ((chars[index] == '>' && index > start && chars[index - 1] == '-')
                || !"()!<>=&|,".contains(chars[index]))
        {
            index += 1;
        }
        let raw: String = chars[start..index].iter().collect();

        match raw.parse::<f64>() {
            Ok(number) => tokens.push(Token::Number(number)),
            Err(_) => tokens.push(Token::Word(raw)),
        }
    }

    tokens
}

/// Deepest `!` / `(` nesting the condition parser accepts. Real mod conditions
/// nest a handful of levels; without a bound a single INI line of `!` or `(`
/// recurses until the stack overflows, and the release profile aborts on that.
pub(super) const MAX_CONDITION_DEPTH: usize = 64;

/// Why a condition could not be evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionError {
    /// The expression nests deeper than [`MAX_CONDITION_DEPTH`].
    TooDeep,
    /// The expression uses syntax this parser cannot decide, such as an unknown
    /// system value (`DRAW_TYPE`) where a value was expected.
    Undecided,
}

/// Evaluate one `if` expression. `Ok` is a decided branch; `Err` means the
/// expression could not be evaluated, and callers fail open (treat the branch
/// as taken) so a preview never loses parts because of an expression this
/// parser does not understand.
#[cfg(test)]
pub fn evaluate(expr: &str, state: &ToggleState) -> Result<bool, ConditionError> {
    evaluate_with(expr, state, None)
}

pub(super) fn evaluate_with(
    expr: &str,
    state: &ToggleState,
    locals: Option<&HashMap<String, String>>,
) -> Result<bool, ConditionError> {
    let tokens = tokenize(expr);
    if tokens.is_empty() {
        return Err(ConditionError::Undecided);
    }

    let mut parser = ExprParser {
        tokens,
        index: 0,
        state,
        locals,
        pass_counts_match: false,
    };
    parser.parse_or(0)?.ok_or(ConditionError::Undecided)
}

pub(super) struct ExprParser<'a> {
    pub(super) tokens: Vec<Token>,
    pub(super) index: usize,
    pub(super) state: &'a ToggleState,
    pub(super) locals: Option<&'a HashMap<String, String>>,
    /// True during section walks in preview mode: engine draw-call counters
    /// (`VERTEX_COUNT`, `INDEX_COUNT`, `FIRST_INDEX`, `FIRST_VERTEX`,
    /// `INSTANCE_COUNT`) match their numeric guards instead of failing closed.
    pub(super) pass_counts_match: bool,
}

impl ExprParser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn take(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.index).cloned();
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    fn take_op(&mut self, wanted: &str) -> bool {
        match self.peek() {
            Some(Token::Op(op)) if op == wanted => {
                self.index += 1;
                true
            }
            _ => false,
        }
    }

    pub(super) fn parse_or(&mut self, depth: usize) -> Result<Option<bool>, ConditionError> {
        let mut value = self.parse_and(depth)?;

        while self.take_op("||") {
            let right = self.parse_and(depth)?;
            value = match (value, right) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            };
        }

        Ok(value)
    }

    fn parse_and(&mut self, depth: usize) -> Result<Option<bool>, ConditionError> {
        let mut value = self.parse_comparison(depth)?;

        while self.take_op("&&") {
            let right = self.parse_comparison(depth)?;
            value = match (value, right) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            };
        }

        Ok(value)
    }

    fn parse_unary_value(&mut self, depth: usize) -> Result<Option<Value>, ConditionError> {
        if depth >= MAX_CONDITION_DEPTH {
            return Err(ConditionError::TooDeep);
        }

        if self.take_op("!") {
            return Ok(self
                .parse_unary_value(depth + 1)?
                .map(|value| Value::Number(if value.truthy() { 0.0 } else { 1.0 })));
        }

        if self.take_op("(") {
            let value = self.parse_or(depth + 1)?;
            self.take_op(")");
            return Ok(value.map(|flag| Value::Number(if flag { 1.0 } else { 0.0 })));
        }

        self.parse_operand()
    }

    fn parse_comparison(&mut self, depth: usize) -> Result<Option<bool>, ConditionError> {
        if depth >= MAX_CONDITION_DEPTH {
            return Err(ConditionError::TooDeep);
        }

        let is_count_word = |token: Option<&Token>| {
            matches!(
                token,
                Some(Token::Word(w))
                    if w.eq_ignore_ascii_case("vertex_count")
                        || w.eq_ignore_ascii_case("index_count")
                        || w.eq_ignore_ascii_case("first_index")
                        || w.eq_ignore_ascii_case("first_vertex")
                        || w.eq_ignore_ascii_case("instance_count")
            )
        };
        if self.pass_counts_match && is_count_word(self.peek()) {
            self.index += 1;
            if let Some(Token::Op(op)) = self.peek().cloned() {
                if ["==", "!=", ">=", "<=", ">", "<"].contains(&op.as_str()) {
                    self.index += 1;
                    let _ = self.parse_unary_value(depth + 1)?;
                    return Ok(Some(true));
                }
            }
            return Ok(Some(true));
        }

        let Some(left) = self.parse_unary_value(depth)? else {
            return Ok(None);
        };
        let Some(Token::Op(op)) = self.peek().cloned() else {
            return Ok(Some(left.truthy()));
        };

        if !["==", "!=", ">=", "<=", ">", "<"].contains(&op.as_str()) {
            return Ok(Some(left.truthy()));
        }

        self.index += 1;
        if self.pass_counts_match && is_count_word(self.peek()) {
            self.index += 1;
            return Ok(Some(true));
        }
        let Some(right) = self.parse_unary_value(depth)? else {
            return Ok(None);
        };

        Ok(Some(match (left, right) {
            (Value::Number(a), Value::Number(b)) => match op.as_str() {
                "==" => a == b,
                "!=" => a != b,
                ">" => a > b,
                "<" => a < b,
                ">=" => a >= b,
                _ => a <= b,
            },
            (left, right) => {
                let a = left.as_text().to_ascii_lowercase();
                let b = right.as_text().to_ascii_lowercase();
                match op.as_str() {
                    "==" => a == b,
                    "!=" => a != b,
                    ">" => a > b,
                    "<" => a < b,
                    ">=" => a >= b,
                    _ => a <= b,
                }
            }
        }))
    }

    fn parse_operand(&mut self) -> Result<Option<Value>, ConditionError> {
        match self.take() {
            Some(Token::Number(number)) => Ok(Some(Value::Number(number))),
            Some(Token::Text(text)) => Ok(Some(Value::Text(text))),
            Some(Token::Var(name)) => {
                // A variable with no saved value and no `[Constants]` default
                // is treated as off (0), so `if $var == 1` branches are not
                // taken by default and the preview does not render every
                // variant just because a setting is missing from the INI.
                let raw = lookup_var(&name, self.state, self.locals).unwrap_or("0");
                match raw.parse::<f64>() {
                    Ok(number) => Ok(Some(Value::Number(number))),
                    Err(_) => Ok(Some(Value::Text(raw.to_string()))),
                }
            }
            Some(Token::Word(name)) => {
                // `DRAW_TYPE == 1` / `active == 1`: 3DMigoto exposes the system
                // values in the same store the `$` variables live in, and the
                // preview seeds the ones it knows (`draw_type`, `active`).
                let lower = name.to_ascii_lowercase();
                if let Some(raw) = lookup_var(&lower, self.state, self.locals) {
                    return match raw.parse::<f64>() {
                        Ok(number) => Ok(Some(Value::Number(number))),
                        Err(_) => Ok(Some(Value::Text(raw.to_string()))),
                    };
                }
                // In preview mode (`draw_type` seeded), D3D resource-property
                // queries evaluate against a live 1920x1080 character pass so
                // anti-dummy/anti-icon guards like `!(ps-t3->Width == 4 && ...)`
                // and live render-target checks like `o0->Width > 0` evaluate
                // accurately instead of failing closed.
                if self.state.value("draw_type").is_some() {
                    if let Some(val) = preview_resource_property(&lower) {
                        return Ok(Some(val));
                    }
                }
                Ok(None)
            }
            // Operators and a missing operand are undecided.
            Some(Token::Op(_)) | None => Ok(None),
        }
    }
}

/// Preview-mode stand-in values for D3D11 resource/viewport queries such as
/// `o0->Width`, `rt_width`, `ps-t3->Width`, and `ps-t2->Format`.
fn preview_resource_property(lower: &str) -> Option<Value> {
    if lower.starts_with("dxgi_format_") {
        return Some(Value::Text(lower.to_string()));
    }
    if matches!(lower, "rt_width" | "res_width" | "window_width") {
        return Some(Value::Number(1920.0));
    }
    if matches!(lower, "rt_height" | "res_height" | "window_height") {
        return Some(Value::Number(1080.0));
    }
    if let Some((slot, prop)) = lower.split_once("->") {
        let is_rt = slot.starts_with('o') && slot[1..].chars().all(|c| c.is_ascii_digit());
        let is_tex = slot.starts_with("ps-t") || slot.starts_with("vs-t") || slot.starts_with("cs-t");
        if is_rt {
            return match prop {
                "width" => Some(Value::Number(1920.0)),
                "height" => Some(Value::Number(1080.0)),
                _ => None,
            };
        }
        if is_tex {
            return match prop {
                "width" | "height" => Some(Value::Number(2048.0)),
                "format" => Some(Value::Text("dxgi_format_unknown".to_string())),
                _ => None,
            };
        }
    }
    None
}

