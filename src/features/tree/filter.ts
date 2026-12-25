import type { TreeNode } from "../../ipc";
import { nodeKey } from "./memory";

/** The children already loaded, by the key of their parent. */
export type Loaded = Map<string, TreeNode[]>;

/** Whether an object below the node, among those loaded, has `query` in its name. */
export const matches = (loaded: Loaded, key: string, query: string): boolean =>
  !!loaded.get(key)?.some(
    (child) => (!child.dir && child.label.toLowerCase().includes(query)) || matches(loaded, nodeKey(child.node), query),
  );
