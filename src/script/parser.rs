//! Tokens into statements (expressions are in `expr.rs`). The first syntax
//! error stops the parse with its line and a fix that names what to write;
//! a missing `end` names the line of the block it closes. Nesting deeper
//! than [`MAX_DEPTH`] is an error (an operator chain `a + b + c` or a
//! `.field`/`[index]`/call chain counts one level a link, since the tree is
//! that deep), so no script can overflow the parser's or compiler's stack.

use super::ast::{Block, Expr, ExprKind, Stmt, StmtKind};
use super::habits;
use super::lexer::{describe, Tok, Token};
use super::Problem;

/// How deep blocks and brackets may nest.
pub const MAX_DEPTH: usize = 60;

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
    pub(super) depth: usize,
}

pub type Parsed<T> = Result<T, Problem>;

/// The statements of a whole script.
pub fn parse(toks: Vec<Token>) -> Parsed<Block> {
    let mut p = Parser { toks, pos: 0, depth: 0 };
    let block = p.block()?;
    match p.peek() {
        Tok::Eof => Ok(block),
        Tok::End => Err(p.error("this end closes nothing", "remove it, or check the block above has one end too many")),
        other => {
            let what = format!("{} can't start a line here", describe(other));
            Err(p.error(what, "a block ends with end; elseif and else only go inside an if"))
        }
    }
}

impl Parser {
    pub(super) fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }

    pub(super) fn peek_at(&self, ahead: usize) -> &Tok {
        &self.toks[(self.pos + ahead).min(self.toks.len() - 1)].tok
    }

    pub(super) fn line(&self) -> u32 {
        self.toks[self.pos].line
    }

    pub(super) fn next(&mut self) -> Tok {
        let tok = self.toks[self.pos].tok.clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        tok
    }

    pub(super) fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == tok {
            self.next();
            true
        } else {
            false
        }
    }

    /// A syntax error at the current token; a habit token reports its own fix.
    pub(super) fn error(&self, what: impl Into<String>, fix: impl Into<String>) -> Problem {
        if let Tok::Habit(h) = self.peek() {
            return habits::problem(self.line(), h);
        }
        Problem::error(self.line(), "syntax", what, fix)
    }

    pub(super) fn expect(&mut self, tok: Tok, fix: &str) -> Parsed<()> {
        if self.eat(&tok) {
            return Ok(());
        }
        let what = format!("expected {} but found {}", describe(&tok), describe(self.peek()));
        Err(self.error(what, fix))
    }

    pub(super) fn name(&mut self, fix: &str) -> Parsed<String> {
        match self.peek().clone() {
            Tok::Name(n) => {
                self.next();
                Ok(n)
            }
            other => Err(self.error(format!("expected a name but found {}", describe(&other)), fix)),
        }
    }

    pub(super) fn enter(&mut self) -> Parsed<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Problem::error(
                self.line(),
                "too_deep",
                format!("blocks, brackets and chains (a + b + ..., a.b.c...) nest more than {MAX_DEPTH} deep"),
                "split it into locals, or move the inner part into its own function",
            ));
        }
        Ok(())
    }

    /// Statements up to (not including) `end`, `else`, `elseif` or the end of the file.
    fn block(&mut self) -> Parsed<Block> {
        self.enter()?;
        let mut out = Vec::new();
        while !matches!(self.peek(), Tok::Eof | Tok::End | Tok::Else | Tok::Elseif) {
            out.push(self.statement()?);
        }
        self.depth -= 1;
        Ok(out)
    }

    /// A block that must close with `end`; `what` and `line` name its opener.
    fn block_to_end(&mut self, what: &str, line: u32) -> Parsed<Block> {
        let body = self.block()?;
        if !self.eat(&Tok::End) {
            let found = describe(self.peek());
            return Err(
                self.error(format!("the {what} on line {line} has no end (found {found})"), "close it with end")
            );
        }
        Ok(body)
    }

    fn statement(&mut self) -> Parsed<Stmt> {
        let line = self.line();
        let kind = match self.peek().clone() {
            Tok::Local => {
                self.next();
                if self.eat(&Tok::Function) {
                    return self.function(line);
                }
                let name = self.name("write local NAME = VALUE")?;
                if matches!(self.peek(), Tok::Comma) {
                    return Err(self.error("one name per local", "write each on its own line: local a = 1"));
                }
                if matches!(self.peek(), Tok::Habit(":")) {
                    return Err(Problem::error(line, "habit", "no type annotations", "write local x = 1"));
                }
                let value = if self.eat(&Tok::Assign) { Some(self.expr()?) } else { None };
                StmtKind::Local { name, value }
            }
            Tok::Function => {
                self.next();
                return self.function(line);
            }
            Tok::If => self.if_statement(line)?,
            Tok::While => {
                self.next();
                let cond = self.condition("while CONDITION do")?;
                self.expect(Tok::Do, "write while CONDITION do ... end")?;
                StmtKind::While { cond, body: self.block_to_end("while", line)? }
            }
            Tok::For => self.for_statement(line)?,
            Tok::Return => {
                self.next();
                let value = if self.ends_statement() { None } else { Some(self.expr()?) };
                if matches!(self.peek(), Tok::Comma) {
                    return Err(self.error("return gives one value", "return a list: return [a, b]"));
                }
                StmtKind::Return(value)
            }
            Tok::Break => {
                self.next();
                StmtKind::Break
            }
            Tok::Do => return Err(self.error("no do blocks on their own", "remove do and its end")),
            _ => self.expression_statement()?,
        };
        Ok(Stmt { kind, line })
    }

    /// Whether the next token can't start an expression (a bare `return`).
    fn ends_statement(&self) -> bool {
        let next_line = self.line() != self.toks[self.pos.saturating_sub(1)].line;
        matches!(self.peek(), Tok::End | Tok::Else | Tok::Elseif | Tok::Eof) || next_line
    }

    fn function(&mut self, line: u32) -> Parsed<Stmt> {
        let name = self.name("write function NAME(A, B) ... end")?;
        if matches!(self.peek(), Tok::Dot | Tok::Habit(":")) {
            return Err(self.error("function names are plain names", "write function NAME(obj, x) and pass obj in"));
        }
        self.expect(Tok::LParen, "write function NAME(A, B) ... end")?;
        let mut params = Vec::new();
        if !self.eat(&Tok::RParen) {
            loop {
                if matches!(self.peek(), Tok::Concat | Tok::Dot) {
                    return Err(self.error("no ... parameters", "take a list instead"));
                }
                params.push(self.name("parameters are names: function f(a, b)")?);
                if self.eat(&Tok::RParen) {
                    break;
                }
                self.expect(Tok::Comma, "separate parameters with , and close with )")?;
            }
        }
        let body = self.block_to_end("function", line)?;
        Ok(Stmt { kind: StmtKind::Function { name, params, body }, line })
    }

    fn if_statement(&mut self, line: u32) -> Parsed<StmtKind> {
        self.next();
        let mut arms = Vec::new();
        let mut otherwise = None;
        loop {
            let cond = self.condition("if CONDITION then")?;
            self.expect(Tok::Then, "write if CONDITION then ... end")?;
            let body = self.block()?;
            arms.push((cond, body));
            if self.eat(&Tok::Elseif) {
                continue;
            }
            if self.eat(&Tok::Else) {
                otherwise = Some(self.block()?);
            }
            if !self.eat(&Tok::End) {
                let found = describe(self.peek());
                return Err(
                    self.error(format!("the if on line {line} has no end (found {found})"), "close it with end")
                );
            }
            break;
        }
        Ok(StmtKind::If { arms, otherwise })
    }

    /// A condition, catching `=` written for `==`.
    fn condition(&mut self, form: &str) -> Parsed<Expr> {
        let cond = self.expr()?;
        if matches!(self.peek(), Tok::Assign) {
            return Err(self.error("= sets a value; compare with ==", format!("write {form} with ==")));
        }
        Ok(cond)
    }

    fn for_statement(&mut self, line: u32) -> Parsed<StmtKind> {
        self.next();
        let var = self.name("write for i = 1, 10 do or for item in list do")?;
        if matches!(self.peek(), Tok::Comma) {
            return Err(
                self.error("for takes one name", "for key in map do ... map[key] ... end, or for item in list do")
            );
        }
        if self.eat(&Tok::Assign) {
            let start = self.expr()?;
            self.expect(Tok::Comma, "write for i = FIRST, LAST[, STEP] do")?;
            let limit = self.expr()?;
            let step = if self.eat(&Tok::Comma) { Some(self.expr()?) } else { None };
            self.expect(Tok::Do, "write for i = FIRST, LAST[, STEP] do ... end")?;
            let body = self.block_to_end("for", line)?;
            return Ok(StmtKind::NumFor { var, start, limit, step, body });
        }
        self.expect(Tok::In, "write for i = 1, 10 do or for item in list do")?;
        let iter = self.expr()?;
        self.expect(Tok::Do, "write for item in list do ... end")?;
        let body = self.block_to_end("for", line)?;
        Ok(StmtKind::ForIn { var, iter, body })
    }

    /// `target = value`, or a call on its own.
    fn expression_statement(&mut self) -> Parsed<StmtKind> {
        let target = self.expr()?;
        if self.eat(&Tok::Assign) {
            if !matches!(target.kind, ExprKind::Name(_) | ExprKind::Field(..) | ExprKind::Index(..)) {
                return Err(Problem::error(
                    target.line,
                    "syntax",
                    "only a name, a .field or a [key] can be set",
                    "write name = value",
                ));
            }
            if matches!(self.peek(), Tok::Comma) {
                return Err(self.error("one value per =", "write each on its own line"));
            }
            let value = self.expr()?;
            return Ok(StmtKind::Assign { target, value });
        }
        if matches!(self.peek(), Tok::Comma) {
            return Err(self.error("one name per =", "write each on its own line: a = 1"));
        }
        if matches!(target.kind, ExprKind::Call(..)) {
            return Ok(StmtKind::Call(target));
        }
        if let ExprKind::Name(name) = &target.kind {
            if habits::fix(name).is_some() {
                return Err(habits::problem(target.line, name));
            }
        }
        Err(Problem::error(
            target.line,
            "syntax",
            "this line does nothing",
            "a line sets something (x = 1) or calls a function (f(x))",
        ))
    }
}
