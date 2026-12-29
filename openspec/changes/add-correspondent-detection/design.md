# Design

1. **Telling words instead of naive Bayes for correspondents.** There are many of them with few letters each, which naive Bayes is bad at: the largest one or the one with the fewest
   words wins, and its probabilities are close to 1 for anybody. Now each correspondent has up to 60 words that are in at least two of its letters and at least 20 times as often in
   those as in the letters of others. A new letter must have 60 % of what its letters usually have, and clearly more than for the next one.
2. **Names are weighed by how often they were right.** Of the filed documents that have a name in them, some are from somebody else: the name of a bank, or of the one who gets
   all the letters. A name that is wrong in half of the cases or more no longer counts. Names on a line with an IBAN or BIC never do: that is where the money goes.
   Legal forms such as "GmbH" are not needed, and names of fewer than three letters are not looked for.
3. **Documents without a correspondent teach nothing.** Nobody may have got to them yet. Before, they counted as "from nobody".
4. **The names are read for each document**, not kept in the model. So a new correspondent is found at once, and one that was deleted is not given any more.
5. **A correspondent with an empty rule counts as *Auto*, without changing it in the database.** That covers imported ones and those other clients make, and what the API answers stays the
   same. The difference from paperless-ngx is in `compat-exceptions.md`.
