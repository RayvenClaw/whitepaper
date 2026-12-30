# Design

1. **Pieces of four letters and whole words.** Pieces are the same in "Rechnung" and "Stromrechnung", and most survive a misread letter. Digits count as one and the same in pieces; whole words keep them,
   because numbers matter in some collections. Everything goes into 2^20 places by a checksum, so that no list of words has to be kept.
2. **One line for each label** (linear support vector machine), instead of naive Bayes for types and a regression over a few words for tags. Each piece counts by how unequally it is spread between the
   documents with the label and those without. That was the best on most collections; with 300 articles it gives fewer types than 1.4.0 did on some samples, and fewer wrong ones.
3. **How sure it has to be** is tried out on documents that were held back, as before. Each held-out part gets weights that have not seen it.
4. **At most 4000 documents** are learned from: some of each label first, then the newest. That keeps time and memory in bounds.
5. **Suggest instead of guess**: a wrong type costs more than an open one, but the right one is mostly among the three most likely. A click is less work than a search in a list.
6. **Birthdays**: a word such as "geb." or "DOB" near the date, the heading of a table column, or a form in which labels and values stand in two blocks. If nothing is said about an old date, the archive is
   asked: another document that clearly calls it a birthday, or three newer ones that have it. Only a clear case counts for other documents, as one mistake would spread.
7. **Correcting**: only on demand, with *Fill in what is missing*, and only a date that is recognised as a birthday. A date that somebody chose cannot be told from one that was found.
