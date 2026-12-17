//! A Z-machine, version 3: the virtual machine Infocom's early text adventures were
//! written for. Kite has one story for it, Zork I ([`ZORK1`], see
//! `resources/zork1/README.md` for where it is from and its licence), which the
//! start-up screen of a crashed tab or a failed page load plays when asked for `zork`.
//!
//! After "The Z-Machine Standards Document" 1.1, as far as version 3 goes. Not done:
//! the transcript and command streams, sound, the split screen (Zork I uses none), and
//! Quetzal: a saved game is in a form of this file's own.
//!
//! The machine runs until the story wants a line ([`State::WantsLine`]) or has ended;
//! what it printed meanwhile is taken with [`Machine::take_output`]. A story that does
//! something it may not (reads outside its memory, divides by zero, …) is stopped with
//! a word of why, never with a panic: every access is checked.

/// Zork I, release 119 (serial number 880429).
pub const ZORK1: &[u8] = include_bytes!("../resources/zork1/zork1.z3");
/// The licence it comes under (MIT, Microsoft's of 2025), which is to go where the story
/// goes: the screen that plays it shows it on `LICENSE`.
pub const ZORK1_LICENSE: &str = include_str!("../resources/zork1/LICENSE");

/// Instructions one call of [`Machine::run`] may take: a turn of Zork I is some tens of
/// thousands, so a story that reaches this is going in circles.
const STEP_LIMIT: u64 = 50_000_000;
/// The deepest the stack and the routine calls may get (Zork I: a few dozen).
const STACK_LIMIT: usize = 16_384;
const FRAME_LIMIT: usize = 1_024;

const ALPHABET_LOWER: &[u8; 26] = b"abcdefghijklmnopqrstuvwxyz";
const ALPHABET_UPPER: &[u8; 26] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
/// (Z-characters 6 and 7 of this alphabet are an escape and the new line.)
const ALPHABET_OTHER: &[u8; 26] = b" \n0123456789.,!?_#'\"/\\-:()";

/// Why a story was stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault(pub String);

type Res<T> = Result<T, Fault>;

fn fault<T>(why: impl Into<String>) -> Res<T> {
    Err(Fault(why.into()))
}

/// What the machine is doing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Between two calls of [`Machine::run`].
    Running,
    /// The story waits for a line: [`Machine::input`].
    WantsLine,
    /// The story has ended (the player quit, or it was stopped).
    Ended,
}

/// The line above a version 3 story: where the player is, and the score and number of
/// moves (or, in stories that count time, the hour and minute).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub place: String,
    pub first: i16,
    pub second: i16,
    /// `first` and `second` are a time, not score and moves.
    pub time: bool,
}

/// Where saved games are kept: one at a time.
pub trait Storage {
    fn save(&mut self, game: &[u8]) -> bool;
    fn load(&mut self) -> Option<Vec<u8>>;
}

/// Keeps the saved game in memory.
#[derive(Default)]
pub struct InMemory(pub Option<Vec<u8>>);

impl Storage for InMemory {
    fn save(&mut self, game: &[u8]) -> bool {
        self.0 = Some(game.to_vec());
        true
    }
    fn load(&mut self) -> Option<Vec<u8>> {
        self.0.clone()
    }
}

/// Keeps the saved game in a file.
pub struct InFile(pub std::path::PathBuf);

impl Storage for InFile {
    fn save(&mut self, game: &[u8]) -> bool {
        if let Some(folder) = self.0.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        // (Written beside it first: a save cut short does not cost the game before.)
        let beside = self.0.with_extension("new");
        std::fs::write(&beside, game).and_then(|_| std::fs::rename(&beside, &self.0)).is_ok()
    }
    fn load(&mut self) -> Option<Vec<u8>> {
        std::fs::read(&self.0).ok()
    }
}

struct Frame {
    return_pc: usize,
    /// The variable the routine's result goes to.
    store: Option<u8>,
    locals: Vec<u16>,
    /// How deep the stack was when the routine was called: it may not take what is below.
    stack_base: usize,
}

pub struct Machine {
    original: Vec<u8>,
    memory: Vec<u8>,
    /// Where the memory a story may write to ends.
    static_base: usize,
    globals: usize,
    objects: usize,
    dictionary: usize,
    abbreviations: usize,
    pc: usize,
    stack: Vec<u16>,
    frames: Vec<Frame>,
    output: String,
    state: State,
    /// The text and parse buffers of the `sread` that waits for a line.
    reading: Option<(usize, usize)>,
    random: u64,
    storage: Box<dyn Storage + Send>,
}

impl Machine {
    /// A machine with `story` loaded, about to start it. Saved games go to `storage`.
    pub fn new(story: &[u8], storage: Box<dyn Storage + Send>) -> Res<Machine> {
        if story.len() < 64 {
            return fault("not a story file");
        }
        if story[0] != 3 {
            return fault(format!("a story for version {} of the machine; this one is version 3", story[0]));
        }
        let word = |at: usize| ((story[at] as usize) << 8) | story[at + 1] as usize;
        let static_base = word(0x0e);
        if static_base < 64 || static_base > story.len() {
            return fault("the story's header is damaged");
        }
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        let mut machine = Machine {
            original: story.to_vec(),
            memory: story.to_vec(),
            static_base,
            globals: word(0x0c),
            objects: word(0x0a),
            dictionary: word(0x08),
            abbreviations: word(0x18),
            pc: word(0x06),
            stack: Vec::new(),
            frames: Vec::new(),
            output: String::new(),
            state: State::Running,
            reading: None,
            random: seed | 1,
            storage,
        };
        machine.reset();
        Ok(machine)
    }

    /// Zork I.
    pub fn zork1(storage: Box<dyn Storage + Send>) -> Machine {
        Machine::new(ZORK1, storage).expect("the story that comes with Kite")
    }

    fn reset(&mut self) {
        let dynamic = self.static_base;
        self.memory[..dynamic].copy_from_slice(&self.original[..dynamic]);
        // What this interpreter is: it has a status line (bit 4 clear), no split screen
        // (bit 5 clear), and its letters are of one width (bit 6 clear).
        self.memory[1] &= !0x70;
        self.pc = ((self.original[6] as usize) << 8) | self.original[7] as usize;
        self.stack.clear();
        self.frames.clear();
        self.frames.push(Frame { return_pc: 0, store: None, locals: Vec::new(), stack_base: 0 });
        self.reading = None;
        self.state = State::Running;
    }

    /// Makes what the story leaves to chance the same every time (for tests).
    pub fn seed(&mut self, seed: u64) {
        self.random = seed | 1;
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// What the story printed since this was last asked.
    pub fn take_output(&mut self) -> String {
        std::mem::take(&mut self.output)
    }

    /// Runs the story until it wants a line or has ended.
    pub fn run(&mut self) -> State {
        if self.state != State::Running {
            return self.state;
        }
        let mut steps = 0u64;
        while self.state == State::Running {
            steps += 1;
            let step = if steps > STEP_LIMIT { fault("it went in circles") } else { self.step() };
            if let Err(Fault(why)) = step {
                self.output.push_str(&format!("\n[The story was stopped: {why}.]\n"));
                self.state = State::Ended;
            }
        }
        self.state
    }

    /// Gives the story the line it waits for, and runs it on.
    pub fn input(&mut self, line: &str) -> State {
        let Some((text, parse)) = self.reading.take() else { return self.state };
        if self.state != State::WantsLine {
            return self.state;
        }
        self.state = State::Running;
        if let Err(Fault(why)) = self.take_line(text, parse, line) {
            self.output.push_str(&format!("\n[The story was stopped: {why}.]\n"));
            self.state = State::Ended;
            return self.state;
        }
        self.run()
    }

    /// The status line, if the story has what it takes (a place to name).
    pub fn status(&self) -> Option<Status> {
        let place = self.word(self.globals).ok()?;
        if place == 0 {
            return None;
        }
        let mut name = String::new();
        self.object_name(place, &mut name).ok()?;
        Some(Status {
            place: name,
            first: self.word(self.globals + 2).ok()? as i16,
            second: self.word(self.globals + 4).ok()? as i16,
            time: self.original[1] & 0x02 != 0,
        })
    }

    // ---- memory -----------------------------------------------------------------

    fn byte(&self, at: usize) -> Res<u8> {
        match self.memory.get(at) {
            Some(&b) => Ok(b),
            None => fault(format!("it read outside its memory, at {at:#x}")),
        }
    }

    fn word(&self, at: usize) -> Res<u16> {
        Ok(((self.byte(at)? as u16) << 8) | self.byte(at + 1)? as u16)
    }

    fn set_byte(&mut self, at: usize, value: u8) -> Res<()> {
        if at >= self.static_base {
            return fault(format!("it wrote to memory that is not its to change, at {at:#x}"));
        }
        self.memory[at] = value;
        Ok(())
    }

    fn set_word(&mut self, at: usize, value: u16) -> Res<()> {
        self.set_byte(at, (value >> 8) as u8)?;
        self.set_byte(at + 1, value as u8)
    }

    fn fetch_byte(&mut self) -> Res<u8> {
        let b = self.byte(self.pc)?;
        self.pc += 1;
        Ok(b)
    }

    fn fetch_word(&mut self) -> Res<u16> {
        let w = self.word(self.pc)?;
        self.pc += 2;
        Ok(w)
    }

    // ---- the stack and variables ---------------------------------------------------

    fn frame(&self) -> &Frame {
        self.frames.last().expect("the first frame is never left")
    }

    fn push(&mut self, value: u16) -> Res<()> {
        if self.stack.len() >= STACK_LIMIT {
            return fault("its stack grew without end");
        }
        self.stack.push(value);
        Ok(())
    }

    fn pop(&mut self) -> Res<u16> {
        if self.stack.len() <= self.frame().stack_base {
            return fault("it took from an empty stack");
        }
        Ok(self.stack.pop().unwrap_or(0))
    }

    fn global_at(&self, variable: u8) -> usize {
        self.globals + 2 * (variable as usize - 16)
    }

    fn variable(&mut self, variable: u8) -> Res<u16> {
        match variable {
            0 => self.pop(),
            1..=15 => match self.frame().locals.get(variable as usize - 1) {
                Some(&v) => Ok(v),
                None => fault("it read a local variable its routine does not have"),
            },
            _ => self.word(self.global_at(variable)),
        }
    }

    fn set_variable(&mut self, variable: u8, value: u16) -> Res<()> {
        match variable {
            0 => self.push(value),
            1..=15 => match self.frames.last_mut().and_then(|f| f.locals.get_mut(variable as usize - 1)) {
                Some(local) => {
                    *local = value;
                    Ok(())
                }
                None => fault("it wrote a local variable its routine does not have"),
            },
            _ => self.set_word(self.global_at(variable), value),
        }
    }

    /// A variable that an instruction names by number (`inc`, `store`, `pull`, …): the
    /// stack's top is then read and written where it is, not taken and put back.
    fn peek_variable(&mut self, variable: u8) -> Res<u16> {
        if variable != 0 {
            return self.variable(variable);
        }
        if self.stack.len() <= self.frame().stack_base {
            return fault("it read the top of an empty stack");
        }
        Ok(*self.stack.last().unwrap_or(&0))
    }

    fn poke_variable(&mut self, variable: u8, value: u16) -> Res<()> {
        if variable != 0 {
            return self.set_variable(variable, value);
        }
        if self.stack.len() <= self.frame().stack_base {
            return self.push(value);
        }
        if let Some(top) = self.stack.last_mut() {
            *top = value;
        }
        Ok(())
    }

    fn store(&mut self, value: u16) -> Res<()> {
        let variable = self.fetch_byte()?;
        self.set_variable(variable, value)
    }

    fn branch(&mut self, condition: bool) -> Res<()> {
        let first = self.fetch_byte()?;
        let offset: i32 = if first & 0x40 != 0 {
            (first & 0x3f) as i32
        } else {
            let value = (((first & 0x3f) as i32) << 8) | self.fetch_byte()? as i32;
            if value & 0x2000 != 0 {
                value - 0x4000
            } else {
                value
            }
        };
        if condition != (first & 0x80 != 0) {
            return Ok(());
        }
        match offset {
            0 => self.ret(0),
            1 => self.ret(1),
            _ => self.jump(offset - 2),
        }
    }

    fn jump(&mut self, by: i32) -> Res<()> {
        let to = self.pc as i64 + by as i64;
        if to < 0 || to as usize >= self.memory.len() {
            return fault("it jumped out of its memory");
        }
        self.pc = to as usize;
        Ok(())
    }

    fn call(&mut self, arguments: &[u16]) -> Res<()> {
        let store = self.fetch_byte()?;
        let Some(&routine) = arguments.first() else { return fault("a call of nothing") };
        if routine == 0 {
            return self.set_variable(store, 0);
        }
        if self.frames.len() >= FRAME_LIMIT {
            return fault("its routines called one another without end");
        }
        let at = routine as usize * 2;
        let count = self.byte(at)? as usize;
        if count > 15 {
            return fault(format!("it called what is not a routine, at {at:#x}"));
        }
        let mut locals = Vec::with_capacity(count);
        for i in 0..count {
            locals.push(self.word(at + 1 + 2 * i)?);
        }
        for (local, &argument) in locals.iter_mut().zip(&arguments[1..]) {
            *local = argument;
        }
        self.frames.push(Frame { return_pc: self.pc, store: Some(store), locals, stack_base: self.stack.len() });
        self.pc = at + 1 + 2 * count;
        Ok(())
    }

    fn ret(&mut self, value: u16) -> Res<()> {
        if self.frames.len() < 2 {
            return fault("it returned from where nothing was called");
        }
        let frame = self.frames.pop().expect("checked above");
        self.stack.truncate(frame.stack_base);
        self.pc = frame.return_pc;
        match frame.store {
            Some(variable) => self.set_variable(variable, value),
            None => Ok(()),
        }
    }

    // ---- objects ------------------------------------------------------------------

    /// Where object `n`'s entry is: after the 31 default property values, nine bytes each
    /// (attributes in four, then parent, sibling, child, and where its properties are).
    fn object(&self, n: u16) -> Res<usize> {
        if n == 0 || n > 255 {
            return fault(format!("it asked for object {n}, which there is not"));
        }
        Ok(self.objects + 62 + (n as usize - 1) * 9)
    }

    /// Parent (4), sibling (5) or child (6) of an object; of object 0, nothing.
    fn relative(&self, n: u16, which: usize) -> Res<u16> {
        if n == 0 {
            return Ok(0);
        }
        Ok(self.byte(self.object(n)? + which)? as u16)
    }

    fn set_relative(&mut self, n: u16, which: usize, to: u16) -> Res<()> {
        let at = self.object(n)? + which;
        self.set_byte(at, to as u8)
    }

    fn attribute(&self, n: u16, attribute: u16) -> Res<bool> {
        if n == 0 {
            return Ok(false);
        }
        if attribute > 31 {
            return fault(format!("it asked for attribute {attribute}, which there is not"));
        }
        Ok(self.byte(self.object(n)? + attribute as usize / 8)? & (0x80 >> (attribute % 8)) != 0)
    }

    fn set_attribute(&mut self, n: u16, attribute: u16, on: bool) -> Res<()> {
        if n == 0 {
            return Ok(());
        }
        if attribute > 31 {
            return fault(format!("it asked for attribute {attribute}, which there is not"));
        }
        let at = self.object(n)? + attribute as usize / 8;
        let bit = 0x80 >> (attribute % 8);
        let now = self.byte(at)?;
        self.set_byte(at, if on { now | bit } else { now & !bit })
    }

    fn remove_object(&mut self, n: u16) -> Res<()> {
        let parent = self.relative(n, 4)?;
        if n == 0 || parent == 0 {
            return Ok(());
        }
        let after = self.relative(n, 5)?;
        let mut at = self.relative(parent, 6)?;
        if at == n {
            self.set_relative(parent, 6, after)?;
        } else {
            // (Among at most 255 objects: a chain longer than that goes in a circle.)
            for _ in 0..256 {
                let next = self.relative(at, 5)?;
                if next == n {
                    self.set_relative(at, 5, after)?;
                    break;
                }
                if next == 0 {
                    break;
                }
                at = next;
            }
        }
        self.set_relative(n, 4, 0)?;
        self.set_relative(n, 5, 0)
    }

    fn insert_object(&mut self, n: u16, into: u16) -> Res<()> {
        if n == 0 || into == 0 {
            return Ok(());
        }
        self.remove_object(n)?;
        let first = self.relative(into, 6)?;
        self.set_relative(n, 5, first)?;
        self.set_relative(into, 6, n)?;
        self.set_relative(n, 4, into)
    }

    fn properties(&self, n: u16) -> Res<usize> {
        Ok(self.word(self.object(n)? + 7)? as usize)
    }

    fn object_name(&self, n: u16, out: &mut String) -> Res<()> {
        let at = self.properties(n)?;
        if self.byte(at)? != 0 {
            self.decode(at + 1, out, 0)?;
        }
        Ok(())
    }

    /// Where the data of a property of an object is, and how many bytes.
    fn property(&self, n: u16, property: u16) -> Res<Option<(usize, usize)>> {
        if n == 0 {
            return Ok(None);
        }
        let table = self.properties(n)?;
        let mut at = table + 1 + 2 * self.byte(table)? as usize;
        loop {
            let size = self.byte(at)?;
            if size == 0 {
                return Ok(None);
            }
            let length = (size >> 5) as usize + 1;
            if (size & 31) as u16 == property {
                return Ok(Some((at + 1, length)));
            }
            // (They are in falling order of number.)
            if ((size & 31) as u16) < property {
                return Ok(None);
            }
            at += 1 + length;
        }
    }

    fn get_property(&self, n: u16, property: u16) -> Res<u16> {
        if property == 0 || property > 31 {
            return fault(format!("it asked for property {property}, which there is not"));
        }
        match self.property(n, property)? {
            Some((at, 1)) => Ok(self.byte(at)? as u16),
            Some((at, _)) => self.word(at),
            None => self.word(self.objects + 2 * (property as usize - 1)),
        }
    }

    fn next_property(&self, n: u16, property: u16) -> Res<u16> {
        if n == 0 {
            return Ok(0);
        }
        let at = if property == 0 {
            let table = self.properties(n)?;
            table + 1 + 2 * self.byte(table)? as usize
        } else {
            match self.property(n, property)? {
                Some((at, length)) => at + length,
                None => return fault(format!("it asked what follows property {property} of an object that has none such")),
            }
        };
        Ok((self.byte(at)? & 31) as u16)
    }

    // ---- text ---------------------------------------------------------------------

    /// Writes the text at `at` to `out`; says where it ends.
    fn decode(&self, at: usize, out: &mut String, depth: u8) -> Res<usize> {
        let mut at = at;
        let mut alphabet = 0u8;
        // What the Z-character before asked for: an abbreviation's table, or the first
        // or second half of a ten-bit character.
        let mut abbreviation: Option<u8> = None;
        let mut ten_bit: Option<Option<u8>> = None;
        loop {
            let word = self.word(at)?;
            at += 2;
            for shift in [10, 5, 0] {
                let z = ((word >> shift) & 31) as u8;
                if let Some(table) = abbreviation.take() {
                    if depth > 0 {
                        return fault("an abbreviation inside an abbreviation");
                    }
                    let entry = self.abbreviations + 2 * (32 * (table as usize - 1) + z as usize);
                    self.decode(self.word(entry)? as usize * 2, out, depth + 1)?;
                    continue;
                }
                match ten_bit.take() {
                    Some(None) => {
                        ten_bit = Some(Some(z));
                        continue;
                    }
                    Some(Some(high)) => {
                        push_zscii(out, ((high as u16) << 5) | z as u16);
                        continue;
                    }
                    None => {}
                }
                let current = std::mem::take(&mut alphabet);
                match z {
                    0 => out.push(' '),
                    1..=3 => abbreviation = Some(z),
                    4 => alphabet = 1,
                    5 => alphabet = 2,
                    6 if current == 2 => ten_bit = Some(None),
                    7 if current == 2 => out.push('\n'),
                    _ => out.push(
                        match current {
                            0 => ALPHABET_LOWER,
                            1 => ALPHABET_UPPER,
                            _ => ALPHABET_OTHER,
                        }[z as usize - 6] as char,
                    ),
                }
            }
            if word & 0x8000 != 0 {
                return Ok(at);
            }
        }
    }

    /// A word as the dictionary has it: its first six Z-characters in four bytes.
    fn encode(word: &[u8]) -> [u8; 4] {
        let mut z: Vec<u8> = Vec::with_capacity(12);
        for &c in word {
            if c.is_ascii_lowercase() {
                z.push(c - b'a' + 6);
            } else if let Some(at) = ALPHABET_OTHER[2..].iter().position(|&o| o == c) {
                z.extend([5, at as u8 + 8]);
            } else {
                z.extend([5, 6, c >> 5, c & 31]);
            }
        }
        z.resize(z.len().max(6), 5);
        let pack = |a: u8, b: u8, c: u8| ((a as u16) << 10) | ((b as u16) << 5) | c as u16;
        let first = pack(z[0], z[1], z[2]);
        let second = pack(z[3], z[4], z[5]) | 0x8000;
        [(first >> 8) as u8, first as u8, (second >> 8) as u8, second as u8]
    }

    /// The dictionary: the characters that are words by themselves, where the entries
    /// start, how long each is and how many there are.
    fn dictionary(&self) -> Res<(Vec<u8>, usize, usize, usize)> {
        let count = self.byte(self.dictionary)? as usize;
        let mut separators = Vec::with_capacity(count);
        for i in 0..count {
            separators.push(self.byte(self.dictionary + 1 + i)?);
        }
        let at = self.dictionary + 1 + count;
        let length = self.byte(at)? as usize;
        if length < 4 {
            return fault("its dictionary is damaged");
        }
        Ok((separators, at + 3, length, self.word(at + 1)? as usize))
    }

    fn look_up(&self, word: &[u8], entries: usize, length: usize, count: usize) -> Res<u16> {
        let wanted = Machine::encode(word);
        for i in 0..count {
            let at = entries + i * length;
            if self.memory.get(at..at + 4) == Some(&wanted[..]) {
                return Ok(at as u16);
            }
        }
        Ok(0)
    }

    /// The line the story waited for (`sread`): into its text buffer in lower case, and
    /// its words, looked up, into its parse buffer.
    fn take_line(&mut self, text: usize, parse: usize, line: &str) -> Res<()> {
        // (Byte 0 says how many letters the buffer takes, less one; a zero ends them.)
        let room = (self.byte(text)? as usize).saturating_sub(1);
        let typed: Vec<u8> = line.chars().filter(|c| (' '..='~').contains(c)).map(|c| c.to_ascii_lowercase() as u8).take(room).collect();
        for (i, &c) in typed.iter().enumerate() {
            self.set_byte(text + 1 + i, c)?;
        }
        self.set_byte(text + 1 + typed.len(), 0)?;

        let (separators, entries, length, count) = self.dictionary()?;
        // The words: runs of anything but spaces and separators, and each separator.
        let mut words: Vec<(usize, usize)> = Vec::new();
        let mut start: Option<usize> = None;
        for (i, &c) in typed.iter().enumerate() {
            let separator = separators.contains(&c);
            if c == b' ' || separator {
                if let Some(s) = start.take() {
                    words.push((s, i - s));
                }
                if separator {
                    words.push((i, 1));
                }
            } else if start.is_none() {
                start = Some(i);
            }
        }
        if let Some(s) = start {
            words.push((s, typed.len() - s));
        }
        words.truncate(self.byte(parse)? as usize);
        self.set_byte(parse + 1, words.len() as u8)?;
        for (i, &(at, len)) in words.iter().enumerate() {
            let entry = self.look_up(&typed[at..at + len], entries, length, count)?;
            let slot = parse + 2 + 4 * i;
            self.set_word(slot, entry)?;
            self.set_byte(slot + 2, len as u8)?;
            self.set_byte(slot + 3, (at + 1) as u8)?;
        }
        Ok(())
    }

    // ---- saved games ----------------------------------------------------------------

    /// The game as it stands: what tells the story's release (so that a game saved from
    /// another is not taken), then the memory the story may change, the stack, and the
    /// routines under way.
    fn snapshot(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.static_base + 4 * self.stack.len() + 256);
        out.extend(b"KZM1");
        out.extend(&self.original[2..4]);
        out.extend(&self.original[0x12..0x18]);
        out.extend(&self.original[0x1c..0x1e]);
        let number = |out: &mut Vec<u8>, n: usize| out.extend((n as u32).to_be_bytes());
        number(&mut out, self.pc);
        number(&mut out, self.static_base);
        out.extend(&self.memory[..self.static_base]);
        number(&mut out, self.stack.len());
        for value in &self.stack {
            out.extend(value.to_be_bytes());
        }
        number(&mut out, self.frames.len());
        for frame in &self.frames {
            number(&mut out, frame.return_pc);
            out.extend(frame.store.map_or(0xffffu16, |v| v as u16).to_be_bytes());
            number(&mut out, frame.stack_base);
            out.push(frame.locals.len() as u8);
            for local in &frame.locals {
                out.extend(local.to_be_bytes());
            }
        }
        out
    }

    /// Takes a saved game in place of the one under way; false, and nothing changed, if
    /// it is not one of this story's or is damaged.
    fn take_snapshot(&mut self, saved: &[u8]) -> bool {
        struct Reader<'a>(&'a [u8]);
        impl Reader<'_> {
            fn bytes(&mut self, n: usize) -> Option<&[u8]> {
                if self.0.len() < n {
                    return None;
                }
                let (head, rest) = self.0.split_at(n);
                self.0 = rest;
                Some(head)
            }
            fn number(&mut self) -> Option<usize> {
                self.bytes(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
            }
            fn word(&mut self) -> Option<u16> {
                self.bytes(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
            }
        }
        let read = || -> Option<(usize, Vec<u8>, Vec<u16>, Vec<Frame>)> {
            let mut r = Reader(saved);
            if r.bytes(4)? != b"KZM1"
                || r.bytes(2)? != &self.original[2..4]
                || r.bytes(6)? != &self.original[0x12..0x18]
                || r.bytes(2)? != &self.original[0x1c..0x1e]
            {
                return None;
            }
            let pc = r.number()?;
            if pc >= self.memory.len() || r.number()? != self.static_base {
                return None;
            }
            let memory = r.bytes(self.static_base)?.to_vec();
            let depth = r.number()?;
            if depth > STACK_LIMIT {
                return None;
            }
            let mut stack = Vec::with_capacity(depth);
            for _ in 0..depth {
                stack.push(r.word()?);
            }
            let count = r.number()?;
            if count == 0 || count > FRAME_LIMIT {
                return None;
            }
            let mut frames = Vec::with_capacity(count);
            let mut base = 0;
            for i in 0..count {
                let return_pc = r.number()?;
                let store = r.word()?;
                let stack_base = r.number()?;
                let locals_count = r.bytes(1)?[0] as usize;
                if return_pc >= self.memory.len()
                    || stack_base < base
                    || stack_base > depth
                    || locals_count > 15
                    || (i == 0) != (store == 0xffff)
                    || (store != 0xffff && store > 255)
                {
                    return None;
                }
                base = stack_base;
                let mut locals = Vec::with_capacity(locals_count);
                for _ in 0..locals_count {
                    locals.push(r.word()?);
                }
                frames.push(Frame { return_pc, store: (store != 0xffff).then_some(store as u8), locals, stack_base });
            }
            r.0.is_empty().then_some((pc, memory, stack, frames))
        };
        let Some((pc, memory, stack, frames)) = read() else { return false };
        self.memory[..self.static_base].copy_from_slice(&memory);
        self.memory[1] &= !0x70;
        self.pc = pc;
        self.stack = stack;
        self.frames = frames;
        true
    }

    // ---- instructions -------------------------------------------------------------

    fn operand(&mut self, kind: u8) -> Res<u16> {
        match kind {
            0 => self.fetch_word(),
            1 => Ok(self.fetch_byte()? as u16),
            _ => {
                let variable = self.fetch_byte()?;
                self.variable(variable)
            }
        }
    }

    fn next_random(&mut self) -> u64 {
        // (xorshift64*)
        self.random ^= self.random >> 12;
        self.random ^= self.random << 25;
        self.random ^= self.random >> 27;
        self.random.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn step(&mut self) -> Res<()> {
        let opcode = self.fetch_byte()?;
        let mut a = [0u16; 4];
        let mut n = 0;
        // The instruction's form: how many operands it has, and of what kinds.
        let (operands, number) = if opcode < 0x80 {
            a[0] = self.operand(if opcode & 0x40 != 0 { 2 } else { 1 })?;
            a[1] = self.operand(if opcode & 0x20 != 0 { 2 } else { 1 })?;
            n = 2;
            (2, opcode & 0x1f)
        } else if opcode < 0xc0 {
            let kind = (opcode >> 4) & 3;
            if kind == 3 {
                (0, opcode & 0x0f)
            } else {
                a[0] = self.operand(kind)?;
                n = 1;
                (1, opcode & 0x0f)
            }
        } else {
            let kinds = self.fetch_byte()?;
            for i in 0..4 {
                let kind = (kinds >> (6 - 2 * i)) & 3;
                if kind == 3 {
                    break;
                }
                a[n] = self.operand(kind)?;
                n += 1;
            }
            (if opcode & 0x20 != 0 { 3 } else { 2 }, opcode & 0x1f)
        };
        let signed = |v: u16| v as i16;
        match (operands, number) {
            // ---- two operands ----
            (2, 1) => self.branch(a[1..n.max(1)].contains(&a[0])),
            (2, 2) => self.branch(signed(a[0]) < signed(a[1])),
            (2, 3) => self.branch(signed(a[0]) > signed(a[1])),
            (2, 4) => {
                let value = signed(self.peek_variable(a[0] as u8)?).wrapping_sub(1);
                self.poke_variable(a[0] as u8, value as u16)?;
                self.branch(value < signed(a[1]))
            }
            (2, 5) => {
                let value = signed(self.peek_variable(a[0] as u8)?).wrapping_add(1);
                self.poke_variable(a[0] as u8, value as u16)?;
                self.branch(value > signed(a[1]))
            }
            (2, 6) => {
                let parent = self.relative(a[0], 4)?;
                self.branch(parent == a[1])
            }
            (2, 7) => self.branch(a[0] & a[1] == a[1]),
            (2, 8) => self.store(a[0] | a[1]),
            (2, 9) => self.store(a[0] & a[1]),
            (2, 10) => {
                let has = self.attribute(a[0], a[1])?;
                self.branch(has)
            }
            (2, 11) => self.set_attribute(a[0], a[1], true),
            (2, 12) => self.set_attribute(a[0], a[1], false),
            (2, 13) => self.poke_variable(a[0] as u8, a[1]),
            (2, 14) => self.insert_object(a[0], a[1]),
            (2, 15) => {
                let value = self.word((a[0] as usize + 2 * a[1] as usize) & 0xffff)?;
                self.store(value)
            }
            (2, 16) => {
                let value = self.byte((a[0] as usize + a[1] as usize) & 0xffff)?;
                self.store(value as u16)
            }
            (2, 17) => {
                let value = self.get_property(a[0], a[1])?;
                self.store(value)
            }
            (2, 18) => {
                let at = self.property(a[0], a[1])?.map_or(0, |(at, _)| at as u16);
                self.store(at)
            }
            (2, 19) => {
                let next = self.next_property(a[0], a[1])?;
                self.store(next)
            }
            (2, 20) => self.store(signed(a[0]).wrapping_add(signed(a[1])) as u16),
            (2, 21) => self.store(signed(a[0]).wrapping_sub(signed(a[1])) as u16),
            (2, 22) => self.store(signed(a[0]).wrapping_mul(signed(a[1])) as u16),
            (2, 23) | (2, 24) if a[1] == 0 => fault("it divided by zero"),
            (2, 23) => self.store(signed(a[0]).wrapping_div(signed(a[1])) as u16),
            (2, 24) => self.store(signed(a[0]).wrapping_rem(signed(a[1])) as u16),
            // ---- one operand ----
            (1, 0) => self.branch(a[0] == 0),
            (1, 1) | (1, 2) => {
                let relative = self.relative(a[0], if number == 1 { 5 } else { 6 })?;
                self.store(relative)?;
                self.branch(relative != 0)
            }
            (1, 3) => {
                let parent = self.relative(a[0], 4)?;
                self.store(parent)
            }
            (1, 4) => {
                // (Of a property's data: its size is in the byte before.)
                let length = if a[0] == 0 { 0 } else { (self.byte(a[0] as usize - 1)? >> 5) as u16 + 1 };
                self.store(length)
            }
            (1, 5) => {
                let value = signed(self.peek_variable(a[0] as u8)?).wrapping_add(1);
                self.poke_variable(a[0] as u8, value as u16)
            }
            (1, 6) => {
                let value = signed(self.peek_variable(a[0] as u8)?).wrapping_sub(1);
                self.poke_variable(a[0] as u8, value as u16)
            }
            (1, 7) | (1, 13) => {
                let mut text = String::new();
                self.decode(if number == 7 { a[0] as usize } else { a[0] as usize * 2 }, &mut text, 0)?;
                self.output.push_str(&text);
                Ok(())
            }
            (1, 9) => self.remove_object(a[0]),
            (1, 10) => {
                let mut text = String::new();
                if a[0] != 0 {
                    self.object_name(a[0], &mut text)?;
                }
                self.output.push_str(&text);
                Ok(())
            }
            (1, 11) => self.ret(a[0]),
            (1, 12) => self.jump(signed(a[0]) as i32 - 2),
            (1, 14) => {
                let value = self.peek_variable(a[0] as u8)?;
                self.store(value)
            }
            (1, 15) => self.store(!a[0]),
            // ---- none ----
            (0, 0) => self.ret(1),
            (0, 1) => self.ret(0),
            (0, 2) | (0, 3) => {
                let mut text = String::new();
                self.pc = self.decode(self.pc, &mut text, 0)?;
                self.output.push_str(&text);
                if number == 3 {
                    self.output.push('\n');
                    return self.ret(1);
                }
                Ok(())
            }
            (0, 4) => Ok(()),
            (0, 5) => {
                // (Saved as it stands before the branch: a restored game goes on from
                // there, as if its save had just worked.)
                let game = self.snapshot();
                let saved = self.storage.save(&game);
                self.branch(saved)
            }
            (0, 6) => {
                let restored = match self.storage.load() {
                    Some(game) => self.take_snapshot(&game),
                    None => false,
                };
                self.branch(restored)
            }
            (0, 7) => {
                self.reset();
                Ok(())
            }
            (0, 8) => {
                let value = self.pop()?;
                self.ret(value)
            }
            (0, 9) => self.pop().map(|_| ()),
            (0, 10) => {
                self.state = State::Ended;
                Ok(())
            }
            (0, 11) => {
                self.output.push('\n');
                Ok(())
            }
            // (The status line is asked for, not drawn: `status`.)
            (0, 12) => Ok(()),
            (0, 13) => {
                // The story's own check of its file: the sum of all bytes after the header.
                let length = (((self.original[0x1a] as usize) << 8) | self.original[0x1b] as usize) * 2;
                let end = if length == 0 { self.original.len() } else { length.min(self.original.len()) };
                let sum = self.original[0x40.min(end)..end].iter().fold(0u16, |sum, &b| sum.wrapping_add(b as u16));
                let wanted = ((self.original[0x1c] as u16) << 8) | self.original[0x1d] as u16;
                self.branch(sum == wanted)
            }
            // ---- any number ----
            (3, 0) => self.call(&a[..n]),
            (3, 1) => self.set_word((a[0] as usize + 2 * a[1] as usize) & 0xffff, a[2]),
            (3, 2) => self.set_byte((a[0] as usize + a[1] as usize) & 0xffff, a[2] as u8),
            (3, 3) => match self.property(a[0], a[1])? {
                Some((at, 1)) => self.set_byte(at, a[2] as u8),
                Some((at, _)) => self.set_word(at, a[2]),
                None => fault(format!("it set property {} of an object that has none such", a[1])),
            },
            (3, 4) => {
                self.reading = Some((a[0] as usize, a[1] as usize));
                self.state = State::WantsLine;
                Ok(())
            }
            (3, 5) => {
                push_zscii(&mut self.output, a[0]);
                Ok(())
            }
            (3, 6) => {
                self.output.push_str(&signed(a[0]).to_string());
                Ok(())
            }
            (3, 7) => {
                let range = signed(a[0]);
                let value = if range > 0 {
                    (self.next_random() % range as u64) as u16 + 1
                } else {
                    // (Told to be predictable from here, or, with 0, not to be.)
                    self.random = if range < 0 {
                        (-(range as i64)) as u64 | 0x1_0000_0001
                    } else {
                        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1
                    };
                    0
                };
                self.store(value)
            }
            (3, 8) => self.push(a[0]),
            (3, 9) => {
                let value = self.pop()?;
                self.poke_variable(a[0] as u8, value)
            }
            // Windows, the transcript and command streams, sound: there are none.
            (3, 10) | (3, 11) | (3, 19) | (3, 20) | (3, 21) => Ok(()),
            _ => fault(format!("an instruction this machine does not know ({opcode:#04x} at {:#x})", self.pc - 1)),
        }
    }
}

/// A character of the machine's set as text: the new line, and what ASCII has.
fn push_zscii(out: &mut String, code: u16) {
    match code {
        13 => out.push('\n'),
        32..=126 => out.push(code as u8 as char),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A saved game the test can look at.
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Option<Vec<u8>>>>);

    impl Storage for Shared {
        fn save(&mut self, game: &[u8]) -> bool {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(game.to_vec());
            true
        }
        fn load(&mut self) -> Option<Vec<u8>> {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    fn start() -> (Machine, String) {
        let mut m = Machine::zork1(Box::new(InMemory::default()));
        m.seed(7);
        assert_eq!(m.run(), State::WantsLine);
        let text = m.take_output();
        (m, text)
    }

    fn say(m: &mut Machine, line: &str) -> String {
        m.input(line);
        m.take_output()
    }

    #[test]
    fn the_story_starts_west_of_the_house() {
        let (m, text) = start();
        assert!(text.contains("ZORK I: The Great Underground Empire"), "{text}");
        assert!(text.contains("Release 119 / Serial number 880429"), "{text}");
        assert!(text.contains("West of House\nYou are standing in an open field west of a white house, with a boarded front door."), "{text}");
        assert!(text.ends_with("\n>"), "{text:?}");
        assert_eq!(m.status(), Some(Status { place: "West of House".into(), first: 0, second: 0, time: false }));
    }

    #[test]
    fn the_mailbox_has_the_leaflet() {
        let (mut m, _) = start();
        assert_eq!(say(&mut m, "open mailbox"), "Opening the small mailbox reveals a leaflet.\n\n>");
        assert_eq!(say(&mut m, "take leaflet"), "Taken.\n\n>");
        let leaflet = say(&mut m, "READ  The Leaflet");
        assert!(leaflet.contains("WELCOME TO ZORK!"), "{leaflet}");
        assert_eq!(m.status().unwrap().second, 3);
        assert_eq!(say(&mut m, "inventory"), "You are carrying:\n  A leaflet\n\n>");
    }

    #[test]
    fn words_it_does_not_know_and_marks_it_does() {
        let (mut m, _) = start();
        assert_eq!(say(&mut m, "frobnicate the mailbox"), "I don't know the word \"frobnicate\".\n\n>");
        assert_eq!(say(&mut m, "xyzzy"), "A hollow voice says \"Fool.\"\n\n>");
        // (A comma and a full stop are words by themselves.)
        let both = say(&mut m, "open mailbox.take leaflet");
        assert!(both.contains("reveals a leaflet") && both.contains("Taken."), "{both}");
        // Nothing, far too much, and what is no letter of the machine's.
        assert_eq!(say(&mut m, ""), "I beg your pardon?\n\n>");
        let long = say(&mut m, &"look ".repeat(400));
        assert!(!long.contains("story was stopped"), "{long}");
        let odd = say(&mut m, "öffne den Briefkasten ☃ \u{0} \t");
        assert!(!odd.contains("story was stopped"), "{odd}");
        assert_eq!(m.state(), State::WantsLine);
    }

    #[test]
    fn into_the_house_and_down_to_the_cellar() {
        let (mut m, _) = start();
        for line in ["south", "east", "open window", "enter"] {
            say(&mut m, line);
        }
        let status = m.status().unwrap();
        assert_eq!((status.place.as_str(), status.first, status.second), ("Kitchen", 10, 4));
        let room = say(&mut m, "west");
        assert!(room.contains("Living Room") && room.contains("trophy case"), "{room}");
        assert_eq!(say(&mut m, "take lamp"), "Taken.\n\n>");
        assert_eq!(say(&mut m, "take sword"), "Taken.\n\n>");
        let rug = say(&mut m, "move rug");
        assert!(rug.contains("closed trap door"), "{rug}");
        assert!(say(&mut m, "open trap door").contains("rickety staircase"));
        assert!(say(&mut m, "turn on lamp").contains("The brass lantern is now on."));
        let cellar = say(&mut m, "down");
        assert!(cellar.contains("Cellar") && cellar.contains("The trap door crashes shut"), "{cellar}");
        let status = m.status().unwrap();
        assert_eq!((status.place.as_str(), status.first), ("Cellar", 35));
    }

    #[test]
    fn a_game_is_saved_and_taken_up_again() {
        let kept = Shared::default();
        let mut m = Machine::zork1(Box::new(kept.clone()));
        m.seed(7);
        m.run();
        m.take_output();
        say(&mut m, "open mailbox");
        say(&mut m, "take leaflet");
        assert_eq!(say(&mut m, "restore"), "Failed.\n\n>");
        assert_eq!(say(&mut m, "save"), "Ok.\n\n>");
        let at_save = m.status();
        for line in ["drop leaflet", "north", "north"] {
            say(&mut m, line);
        }
        assert_eq!(m.status().unwrap().place, "Forest Path");
        assert_eq!(say(&mut m, "restore"), "Ok.\n\n>");
        assert_eq!(m.status(), at_save);
        assert_eq!(say(&mut m, "inventory"), "You are carrying:\n  A leaflet\n\n>");

        // Another machine takes the same game up (the file outlives the tab).
        let mut other = Machine::zork1(Box::new(kept.clone()));
        other.run();
        other.take_output();
        assert_eq!(say(&mut other, "restore"), "Ok.\n\n>");
        assert_eq!(say(&mut other, "inventory"), "You are carrying:\n  A leaflet\n\n>");

        // A damaged one is refused, whole or in part, and the game goes on as it was.
        let good = kept.0.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap();
        for bad in [Vec::new(), b"KZM1".to_vec(), good[..good.len() - 1].to_vec(), good[..40].to_vec(), [&good[..], &[0]].concat(), vec![0xff; good.len()]] {
            *kept.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(bad);
            assert_eq!(say(&mut other, "restore"), "Failed.\n\n>");
            assert_eq!(say(&mut other, "inventory"), "You are carrying:\n  A leaflet\n\n>");
        }
        // (Every length is said in it: one made too large is not believed.)
        for at in [14, 18, 22 + other.static_base] {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&[0xff; 4]);
            *kept.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(bad);
            assert_eq!(say(&mut other, "restore"), "Failed.\n\n>");
        }
    }

    #[test]
    fn a_game_saved_to_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("games/zork1.sav");
        let mut m = Machine::zork1(Box::new(InFile(path.clone())));
        m.seed(7);
        m.run();
        m.take_output();
        assert_eq!(say(&mut m, "restore"), "Failed.\n\n>");
        say(&mut m, "open mailbox");
        assert_eq!(say(&mut m, "save"), "Ok.\n\n>");
        assert!(path.exists() && !path.with_extension("new").exists());
        let mut other = Machine::zork1(Box::new(InFile(path.clone())));
        other.run();
        other.take_output();
        assert_eq!(say(&mut other, "restore"), "Ok.\n\n>");
        assert_eq!(other.status().unwrap().second, m.status().unwrap().second);
        // Where nothing can be written, the story says that it failed and goes on.
        let mut nowhere = Machine::zork1(Box::new(InFile("/proc/nowhere/zork1.sav".into())));
        nowhere.run();
        nowhere.take_output();
        assert_eq!(say(&mut nowhere, "save"), "Failed.\n\n>");
        assert_eq!(nowhere.state(), State::WantsLine);
    }

    #[test]
    fn the_file_checks_itself_restarts_and_ends() {
        let (mut m, _) = start();
        let check = say(&mut m, "$verify");
        assert!(check.contains("The disk is correct."), "{check}");
        say(&mut m, "north");
        let asked = say(&mut m, "restart");
        assert!(asked.contains("Do you wish to restart?"), "{asked}");
        let again = say(&mut m, "y");
        assert!(again.contains("Restarting.") && again.contains("West of House"), "{again}");
        assert_eq!(m.status().unwrap().second, 0);
        let asked = say(&mut m, "quit");
        assert!(asked.contains("Do you wish to leave the game?"), "{asked}");
        say(&mut m, "y");
        assert_eq!(m.state(), State::Ended);
        // (Nothing more happens to one that has ended.)
        assert_eq!(say(&mut m, "look"), "");
    }

    #[test]
    fn other_files_are_refused() {
        assert!(Machine::new(b"", Box::new(InMemory::default())).is_err());
        assert!(Machine::new(&[5u8; 100], Box::new(InMemory::default())).is_err());
        // A version 3 file of nothing but zeros has no memory of its own to speak of.
        let mut zeros = vec![0u8; 100];
        zeros[0] = 3;
        assert!(Machine::new(&zeros, Box::new(InMemory::default())).is_err());
        // A story damaged anywhere is stopped with a word, whatever it does.
        for at in (64..ZORK1.len()).step_by(997) {
            let mut story = ZORK1.to_vec();
            for b in &mut story[at..(at + 40).min(ZORK1.len())] {
                *b = b.wrapping_mul(31).wrapping_add(at as u8);
            }
            if let Ok(mut m) = Machine::new(&story, Box::new(InMemory::default())) {
                m.seed(1);
                m.run();
                for line in ["look", "open mailbox", "north", "inventory", "save", "restore"] {
                    m.input(line);
                }
            }
        }
    }

    /// Thousands of turns of whatever the dictionary holds: the story is never stopped.
    #[test]
    fn a_long_game_of_chance() {
        let (mut m, _) = start();
        let (_, entries, length, count) = m.dictionary().unwrap();
        let mut words = Vec::new();
        for i in 0..count {
            let mut word = String::new();
            m.decode(entries + i * length, &mut word, 0).unwrap();
            words.push(word);
        }
        assert!(words.len() > 600 && words.iter().any(|w| w == "mailbo") && words.iter().any(|w| w == "xyzzy"), "{}", words.len());
        let mut chance = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |below: usize| {
            chance ^= chance << 13;
            chance ^= chance >> 7;
            chance ^= chance << 17;
            (chance % below as u64) as usize
        };
        let common = [
            "north",
            "south",
            "east",
            "west",
            "up",
            "down",
            "take all",
            "open window",
            "enter",
            "turn on lamp",
            "y",
            "kill troll with sword",
            "drop all",
            "look",
            "again",
        ];
        let mut turns = 0;
        for _ in 0..6000 {
            let line = if next(3) == 0 {
                common[next(common.len())].to_owned()
            } else {
                (0..1 + next(4)).map(|_| words[next(words.len())].clone()).collect::<Vec<_>>().join(" ")
            };
            // (The words that end the game or start it over are answered with no.)
            let line = if matches!(line.split(' ').next(), Some("quit" | "q" | "restar")) { "look".to_owned() } else { line };
            m.input(&line);
            let text = m.take_output();
            assert!(!text.contains("story was stopped"), "after {line:?}: {text}");
            if m.state() == State::Ended {
                // (Killed for the third time, the story ends by itself.)
                m.reset();
                m.run();
                m.take_output();
            }
            turns += 1;
        }
        assert_eq!(turns, 6000);
    }

    #[test]
    fn words_as_the_dictionary_has_them() {
        // "mailbo": six letters of the first alphabet.
        let m = Machine::zork1(Box::new(InMemory::default()));
        let (_, entries, length, count) = m.dictionary().unwrap();
        assert_ne!(m.look_up(b"mailbox", entries, length, count).unwrap(), 0);
        assert_ne!(m.look_up(b"mailbo", entries, length, count).unwrap(), 0);
        assert_eq!(m.look_up(b"mailb", entries, length, count).unwrap(), 0);
        assert_ne!(m.look_up(b",", entries, length, count).unwrap(), 0);
        assert_ne!(m.look_up(b"\"", entries, length, count).unwrap(), 0);
        assert_eq!(Machine::encode(b"a"), [0x18, 0xa5, 0x94, 0xa5]);
        // A digit takes two Z-characters (a shift and itself), others four.
        assert_eq!(Machine::encode(b"1"), [0x15, 0x25, 0x94, 0xa5]);
        assert_eq!(Machine::encode(b"$ve"), Machine::encode(b"$verify"));
    }
}
