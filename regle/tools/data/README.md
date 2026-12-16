# Wordlist data

- `google-20k.txt` — top 20,000 English words by frequency from [first20hours/google-10000-english](https://github.com/first20hours/google-10000-english) (derived from Google's Trillion Word Corpus; MIT license).
- Combined by [`../near_anagram_gen.py`](../near_anagram_gen.py) with `/usr/share/dict/words` (`wamerican` on Debian/Ubuntu) to drop proper nouns, acronyms, and non-words while keeping everyday English vocabulary.
