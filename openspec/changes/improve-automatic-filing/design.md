# Design

1. **Logistic regression for each label instead of one naive Bayes.** Only up to 150 words that are off from chance (chi-squared above 8, or half the number of documents if that is less) are used; with all words a few examples teach
   what was there by chance. The sender counts as a word of its own, since who writes says much about what.
2. **Each label finds its own threshold.** With six or more examples a third is held back by turns, and the label is given only from where 85 % of those would have been right. If there is no
   such point the label is left alone. With three to five examples a fixed, high one is used.
3. **A document without a type teaches nothing about types**; it may just not have got one. A missing tag does count: documents have many, and the inbox is left out.
4. **When to learn**: a checksum of what is learned from (labels, names, assignments, lengths of texts) is looked at every minute. After learning there is a break of 50 times what it took. For one label at most 1000 documents with it and 3000
   without are looked at, so the time grows slowly with the archive. The model has only the words it needs: 30 KB instead of 600.
5. **Suggested or given.** A document has one correspondent and one type, and a wrong one is easily seen. Tags pile up, and a storage path moves the file: without *Auto* they are only suggested.
6. **Fuzzy rules** first look for where any piece of the text is alike (one pass over the text), and compare exactly only there. The results are the same, which a test checks.
7. ***Fill in* uses only labels the user sees**, never the inbox tag, and only fills what is empty. What it files is learned from like anything else outside the inbox: somebody asked for it.
8. **New senders are suggested, not made.** What stands before "GmbH" is mostly, but not always, the sender.
