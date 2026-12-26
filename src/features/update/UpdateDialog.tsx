import { Modal } from "../../app/Modal";
import { useT } from "../../app/store";
import { useUpdate } from "./store";
import { UpdatePanel } from "./UpdatePanel";

export function UpdateDialog() {
  const t = useT();
  const open = useUpdate((s) => s.dialog);
  const status = useUpdate((s) => s.status);
  const show = useUpdate((s) => s.show);
  if (!open || status === "idle" || status === "current" || status === "checking") return null;
  // An installation under way cannot be left.
  const close = () => status !== "installing" && show(false);
  return (
    <Modal label={t("Updates")} onClose={close}>
      <h2>{t("Updates")}</h2>
      <UpdatePanel close={close} />
    </Modal>
  );
}
