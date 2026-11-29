import assert from "node:assert/strict"
import { mkdtemp, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import { join } from "node:path"
import test from "node:test"

import {
  physicalSize,
  selectPlatform,
  selectPlatformViewport,
  validateExactImageSize,
  validateGpuiMetadata,
} from "./first-screen.mjs"

const screens = {
  viewport: {
    width: 800,
    height: 600,
    deviceScaleFactor: 2,
  },
  windowsViewport: {
    width: 800,
    height: 600,
    deviceScaleFactor: 1,
  },
}

test("selects the Windows viewport at DPR 1", () => {
  assert.equal(selectPlatform("win32"), "windows")
  assert.deepEqual(selectPlatformViewport(screens, "win32"), screens.windowsViewport)
  assert.deepEqual(physicalSize(selectPlatformViewport(screens, "win32")), {
    width: 800,
    height: 600,
  })
})

test("selects the macOS viewport at DPR 2", () => {
  assert.equal(selectPlatform("darwin"), "macos")
  assert.deepEqual(selectPlatformViewport(screens, "darwin"), screens.viewport)
  assert.deepEqual(physicalSize(selectPlatformViewport(screens, "darwin")), {
    width: 1600,
    height: 1200,
  })
})

test("rounds fractional physical sizes", () => {
  assert.deepEqual(physicalSize({ width: 800.5, height: 600.5, deviceScaleFactor: 1.5 }), {
    width: 1201,
    height: 901,
  })
})

test("rejects non-exact image dimensions", () => {
  assert.throws(
    () =>
      validateExactImageSize(
        { width: 1599, height: 1200 },
        { width: 1600, height: 1200 },
        "GPUI dark"
      ),
    /GPUI dark: expected 1600x1200 physical pixels, got 1599x1200/
  )
})

test("rejects missing gpui metadata", async () => {
  const directory = await mkdtemp(join(tmpdir(), "first-screen-"))
  try {
    await assert.rejects(
      () => validateGpuiMetadata(directory, "dark", { width: 800, height: 600 }, 1),
      /gpui\.json: missing/
    )
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})
