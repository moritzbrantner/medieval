# The models

What Medieval shows from Blender is made here, and only Medieval uses it.

| Kit | What it is | Built by |
| --- | --- | --- |
| [`battle-army`](battle-army.md) | a levy, a spearman, an archer and a mounted knight, with their movements | `battle-army.ts` |

The recipes are in `recipes/`, the finished models in `../assets/kits/<name>`. Nobody needs Blender to build or play the game.

## Changing a model

[asset-tooling](https://github.com/moritzbrantner/asset-tooling) is the tool: a checkout beside this repository, with `bun install` done, Blender (`mise run setup:blender` there) and KTX-Software's `ktx`.

```sh
ASSET_TOOLING_BLENDER=<blender> bun kits/battle-army.ts
```

That builds in `target/kits/battle-army`, checks what the kit may cost, and writes `assets/kits/battle-army`. Commit the recipe and the models together. Files there are named by their contents, so a changed piece adds only itself. Do not commit pictures of the models.

`ASSET_TOOLING_BLENDER=<blender> bun test --timeout 120000 kits/test/<name>.test.ts` builds a kit and checks it. CI does not run it.

`sources/` holds what the build starts from: the dressed soldiers, the horse and the recorded clips. `node scripts/stage-battle-kits.mjs` packs what the game uses of the kit for the page and the desktop bundle.

The land, the plants, the rocks and the castle are not here: other games use them too, so they are releases, each pinned in `assets/kits/<release>.pin.json` and fetched by `scripts/fetch-kits.sh`.
