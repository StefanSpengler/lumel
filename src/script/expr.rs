//! Expressions, by precedence from loosest: `or`, `and`, comparisons,
//! `..`, `+ -`, `* / %`, then `not` and unary `-`, then calls, `.field`
//! and `[index]`. Every binary operator groups to the left. A habit token
//! right after a value (`a ~= b`, `obj:f()`, `if x:`) is reported with its fix.

use super::ast::{BinOp, Expr, ExprKind, UnOp};
use super::habits;
use super::lexer::{describe, Tok};
use super::parser::{Parsed, Parser};
use super::Problem;

fn binop(tok: &Tok) -> Option<(u8, Option<BinOp>)> {
    Some(match tok {
        Tok::Or => (1, None),
        Tok::And => (2, None),
        Tok::Eq => (3, Some(BinOp::Eq)),
        Tok::Ne => (3, Some(BinOp::Ne)),
        Tok::Lt => (3, Some(BinOp::Lt)),
        Tok::Le => (3, Some(BinOp::Le)),
        Tok::Gt => (3, Some(BinOp::Gt)),
        Tok::Ge => (3, Some(BinOp::Ge)),
        Tok::Concat => (4, Some(BinOp::Concat)),
        Tok::Plus => (5, Some(BinOp::Add)),
        Tok::Minus => (5, Some(BinOp::Sub)),
        Tok::Star => (6, Some(BinOp::Mul)),
        Tok::Slash => (6, Some(BinOp::Div)),
        Tok::Percent => (6, Some(BinOp::Mod)),
        _ => return None,
    })
}

const UNARY: u8 = 7;

impl Parser {
    pub(super) fn expr(&mut self) -> Parsed<Expr> {
        self.binary(1)
    }

    fn binary(&mut self, min: u8) -> Parsed<Expr> {
        self.enter()?;
        let mut left = self.unary()?;
        // Each operator in a chain is one more level of the tree the
        // compiler walks, so it counts towards the depth like a bracket.
        let mut links = 0;
        loop {
            if let Tok::Habit(h) = self.peek() {
                return Err(habits::problem(self.line(), h));
            }
            let Some((prec, op)) = binop(self.peek()) else { break };
            if prec < min {
                break;
            }
            let line = self.line();
            self.enter()?;
            links += 1;
            self.next();
            let right = Box::new(self.binary(prec + 1)?);
            let left_box = Box::new(left);
            let kind = match (prec, op) {
                (1, _) => ExprKind::Or(left_box, right),
                (2, _) => ExprKind::And(left_box, right),
                (_, Some(op)) => ExprKind::Binary(op, left_box, right),
                _ => unreachable!("every operator but and/or has a BinOp"),
            };
            left = Expr { kind, line };
        }
        self.depth -= 1 + links;
        Ok(left)
    }

    fn unary(&mut self) -> Parsed<Expr> {
        let line = self.line();
        let op = match self.peek() {
            Tok::Not => UnOp::Not,
            Tok::Minus => UnOp::Neg,
            _ => return self.postfix(),
        };
        self.next();
        let operand = self.binary(UNARY)?;
        if let (UnOp::Neg, ExprKind::Num(n)) = (op, &operand.kind) {
            return Ok(Expr { kind: ExprKind::Num(-n), line });
        }
        Ok(Expr { kind: ExprKind::Unary(op, Box::new(operand)), line })
    }

    fn postfix(&mut self) -> Parsed<Expr> {
        let mut e = self.primary()?;
        let mut links = 0;
        loop {
            let line = self.line();
            if matches!(self.peek(), Tok::LParen | Tok::Dot | Tok::LBracket) {
                self.enter()?; // a call, field or index is one more level, like an operator
                links += 1;
            }
            match self.peek() {
                Tok::LParen => {
                    self.next();
                    let args = self.items(Tok::RParen, "separate values with , and close the call with )")?;
                    e = Expr { kind: ExprKind::Call(Box::new(e), args), line };
                }
                Tok::Dot => {
                    self.next();
                    let name = self.name("write value.NAME")?;
                    e = Expr { kind: ExprKind::Field(Box::new(e), name), line };
                }
                Tok::LBracket => {
                    self.next();
                    self.enter()?;
                    let index = self.expr()?;
                    self.depth -= 1;
                    self.expect(Tok::RBracket, "close the index with ]")?;
                    e = Expr { kind: ExprKind::Index(Box::new(e), Box::new(index)), line };
                }
                Tok::Str(_) | Tok::LBrace if matches!(e.kind, ExprKind::Name(_)) && line == e.line => {
                    return Err(self.error("calls need brackets", "write f(\"text\"), not f \"text\""));
                }
                _ => {
                    self.depth -= links;
                    return Ok(e);
                }
            }
        }
    }

    /// Values separated by commas up to `close` (a trailing comma is fine).
    fn items(&mut self, close: Tok, fix: &str) -> Parsed<Vec<Expr>> {
        self.enter()?;
        let mut items = Vec::new();
        while !self.eat(&close) {
            items.push(self.expr()?);
            if !self.eat(&Tok::Comma) {
                self.expect(close.clone(), fix)?;
                break;
            }
        }
        self.depth -= 1;
        Ok(items)
    }

    fn primary(&mut self) -> Parsed<Expr> {
        let line = self.line();
        let kind = match self.peek().clone() {
            Tok::Nil => ExprKind::Nil,
            Tok::True => ExprKind::Bool(true),
            Tok::False => ExprKind::Bool(false),
            Tok::Num(n) => ExprKind::Num(n),
            Tok::Str(s) => ExprKind::Str(s),
            Tok::Name(n) => ExprKind::Name(n),
            Tok::LParen => {
                self.next();
                self.enter()?;
                let e = self.expr()?;
                self.depth -= 1;
                self.expect(Tok::RParen, "close the bracket with )")?;
                return Ok(e);
            }
            Tok::LBracket => {
                self.next();
                let items = self.items(Tok::RBracket, "separate items with , and close the list with ]")?;
                return Ok(Expr { kind: ExprKind::List(items), line });
            }
            Tok::LBrace => {
                self.next();
                return self.map(line);
            }
            Tok::Function => {
                return Err(self.error(
                    "no functions inside expressions",
                    "declare function NAME(...) ... end at the top level and use NAME",
                ))
            }
            other => {
                let what = format!("expected a value but found {}", describe(&other));
                return Err(self.error(what, "a value is a number, \"text\", a name, a call, [list] or {map}"));
            }
        };
        self.next();
        Ok(Expr { kind, line })
    }

    /// `{name = value, [key] = value}` after the `{`.
    fn map(&mut self, line: u32) -> Parsed<Expr> {
        self.enter()?;
        let mut entries = Vec::new();
        while !self.eat(&Tok::RBrace) {
            let key_line = self.line();
            let key = match (self.peek().clone(), self.peek_at(1)) {
                (Tok::Name(n), Tok::Assign) => {
                    self.next();
                    Expr { kind: ExprKind::Str(n), line: key_line }
                }
                (Tok::LBracket, _) => {
                    self.next();
                    let key = self.expr()?;
                    self.expect(Tok::RBracket, "write [KEY] = VALUE")?;
                    key
                }
                _ => {
                    return Err(Problem::error(
                        key_line,
                        "syntax",
                        "a map entry needs a key",
                        "lists are [1, 2, 3]; maps are {name = value, [\"any key\"] = value}",
                    ))
                }
            };
            self.expect(Tok::Assign, "write name = value inside { }")?;
            entries.push((key, self.expr()?));
            if !self.eat(&Tok::Comma) {
                self.expect(Tok::RBrace, "separate entries with , and close the map with }")?;
                break;
            }
        }
        self.depth -= 1;
        Ok(Expr { kind: ExprKind::Map(entries), line })
    }
}
