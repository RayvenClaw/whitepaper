import { api } from "./api";
import { recount } from "./menu";
import { attempt, toast } from "./ui";

/** Says that documents were moved to the trash, and offers to take that back; `then` shows them again. */
export function trashed(what: string, documents: number[], then: () => void) {
  const undo = () =>
    void attempt(async () => {
      await api("/api/trash/", { method: "POST", json: { action: "restore", documents } });
      recount();
      then();
    });
  toast(`${what} moved to the trash`, false, ["Undo", undo]);
}
