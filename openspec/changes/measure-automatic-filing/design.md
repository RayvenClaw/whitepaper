# Design

1. **Complement naive Bayes for what a document has one of.** With 300 articles it was as good as a support vector machine and logistic regression over all words, and needs one pass over the documents.
   Each document can be tried out exactly as if it was not there, by taking its own counts away.
2. **Clear words first.** Naive Bayes adds up all words, and a lot of text that says nothing drowns out the one word that decides, such as "Rechnung". So the regression for each label stays in front, and
   only gives what is a clear case (a wrong one counts as much as four right ones).
3. **Where to stop**: where the right ones are the most ahead of the wrong ones. A wrong tag counts once, a wrong type one and a half times. A fixed share of 85 % had left most types open.
4. **Types with a rule take part, but are not given**: a document that looks like one of those is not forced into another.
5. **The benchmark is black-box**: it uploads over the API and reads the result, so that it also runs with older versions. The documents are not in the repository: their licences are their own.
   Tuning used one fifth of the documents, the numbers come from another.
6. **`evaluate` is a command**, not a page: it is for those who run the server, and takes minutes with a large archive. It goes by how documents are filed now, and says so.
