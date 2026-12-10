# Vice Silicon launcher preview

The SwiftUI launcher source for the experimental Vice Silicon macOS graphics runtime. The launcher is a separate Swift package. It requires a compatible local xhost runtime and authorized local inputs to run a title.

## Build and test

Open the Launcher folder in Xcode 16 or later and use Product → Test, or run `swift test` from this directory with Swift 6 on macOS 15 or newer. The tests use temporary fixtures and do not start the game.

## Current preview

- One-shot lighting replays copy the baseline save and hold the input, render resolution, and frame-generation mode fixed.
- The launcher includes a spatial MetalFX comparison case. It requires an xhost build with the matching spatial option.
- The latest local runtime experiment budgets texture uploads together with texture promotions. Gameplay feedback suggests camera movement has improved in parts of the prologue. Cutscene hitches, late assets, and uneven character motion remain under investigation.

This source preview contains no game files, saves, compiled runtime, or shader caches. Vice Silicon is an independent project based on Victory. Preserve upstream copyright and license notices when redistributing inherited source. See the repository's GPL license.
