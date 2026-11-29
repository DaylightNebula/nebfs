// Node backend: `node --experimental-strip-types --test node.test.ts`
// (see README.md for the wasm-pack build it needs first).
import { after, test } from "node:test";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import assert from "node:assert/strict";

import { node_file_system, VirtualFile } from "../neb-fs/pkg-node/neb_fs.js";
import { tests, type Backend } from "./suite.ts";

const dir = await mkdtemp(`${tmpdir()}/neb-fs-`);
after(() => rm(dir, { recursive: true, force: true }));

const backend: Backend = { fileSystem: node_file_system, VirtualFile, dir };

for (const [name, run] of tests) {
    test(name, () => run(backend));
}

// Directory operations are only implemented by the Node backend so far, so
// they are checked here rather than in the shared suite.
test("createDirAll, listDir and exists", async () => {
    const fs = node_file_system();
    await node_file_system().createDirAll(`${dir}/listing/sub`);
    await node_file_system().writeText(`${dir}/listing/one.md`, "one");

    const list = await fs.listDir(`${dir}/listing`);
    assert.deepEqual(list, { directories: ["sub"], files: ["one.md"] });
    assert.equal(await node_file_system().exists(`${dir}/listing/one.md`), true);
    assert.equal(await node_file_system().exists(`${dir}/listing/none.md`), false);
});

test("rename moves a file", async () => {
    await node_file_system().writeText(`${dir}/from.txt`, "moved");
    await node_file_system().rename(`${dir}/from.txt`, `${dir}/to.txt`);
    assert.equal(await node_file_system().readText(`${dir}/to.txt`), "moved");
    assert.equal(await node_file_system().exists(`${dir}/from.txt`), false);

    const file = new VirtualFile(node_file_system(), `${dir}/to.txt`);
    assert.equal(await file.exists(), true);
});
