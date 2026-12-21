//! What is wrong in a text, and what it might have been: `spell <file.dic>[,<file.dic>…]
//! <text file>`.

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(files), Some(text)) = (arguments.next(), arguments.next()) else {
        println!("The system's dictionaries: {:?}", kweb_spelling::dictionaries::installed());
        return;
    };
    let text = std::fs::read_to_string(text).expect("the text cannot be read");
    kweb_spelling::configure(Some(kweb_spelling::Settings { dictionaries: files.split(',').map(Into::into).collect(), words: vec![] }));
    let began = std::time::Instant::now();
    let mut wrong = kweb_spelling::misspelled(&text);
    while wrong.is_none() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        wrong = kweb_spelling::misspelled(&text);
    }
    println!("first answer after {} ms", began.elapsed().as_millis());
    let began = std::time::Instant::now();
    let wrong = kweb_spelling::misspelled(&text).unwrap_or_default();
    println!("again: {:.2} ms, {} of {} words are not known", began.elapsed().as_secs_f64() * 1000., wrong.len(), text.split_whitespace().count());
    let characters: Vec<char> = text.chars().collect();
    for word in wrong.iter().take(40) {
        let word: String = characters[word.start as usize..word.end as usize].iter().collect();
        let began = std::time::Instant::now();
        let suggestions = kweb_spelling::suggestions(&word);
        println!("{word}: {} ({} ms)", suggestions.join(", "), began.elapsed().as_millis());
    }
}
