<p align="right">
  <a href="README.md">English</a> · <b>한국어</b> · <a href="README.ja.md">日本語</a> · <a href="README.zh-CN.md">简体中文</a>
</p>

<h1 align="center">modelique</h1>

<p align="center">
  <b>모델링 주변 작업을 명령줄에서 한 단계씩 하는 프로그램 하나.</b><br>
  모든 변경은 눈으로 보고, 비교하고, 되돌릴 수 있습니다. 그래서 스크립트와 AI 에이전트에 맞습니다.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/version-0.1.0-6366f1.svg" alt="Version 0.1.0">
  <img src="https://img.shields.io/badge/rust-2024_edition-orange.svg?logo=rust" alt="Rust 2024 edition">
  <img src="https://img.shields.io/badge/files-.blend_%7C_GLB_%7C_OBJ-0f766e.svg" alt="Files: .blend, GLB and OBJ">
  <a href="#ai-에이전트와-함께-쓰기"><img src="https://img.shields.io/badge/agent-skill-8A2BE2.svg" alt="Agent skill"></a>
</p>

## modelique란

modelique는 `.blend`, `.glb`, `.obj`를 작업 폴더에 엽니다. 모든 명령은 그 폴더에서 일하고, 원래 파일은 그대로 둡니다.
`save`와 `export`는 새 파일을 씁니다. 창이 없는 프로그램 하나입니다.

- **한 일을 눈으로 확인**: `render`는 읽을 수 있는 점 번호와 함께 모델을 그리고, 전후를 나란히 보여 줍니다.
- **무엇이든 되돌리기**: 변경 하나가 `undo` 한 단계입니다.
- **옛 상태를 보고 낸 변경 막기**: 바꾸는 명령은 어느 상태를 보고 낸 것인지 적습니다. 그 뒤에 폴더가 바뀌었으면 거절합니다.
- **끝낸 곳 지키기**: `mesh select`로 이름을 붙이고 `mesh lock`으로 잠그면 어떤 명령도 옮기지 않습니다.
- **나쁜 면 찾기**: `check`는 납작해진 면, 접힌 면, 뒤집힌 면, 서로 뚫고 지나가는 면을 셉니다.
- **양쪽을 똑같이**: `symmetry`를 켜면 한쪽의 변경이 반대쪽에도 갑니다.

## 칸

| 칸 | 하는 일 | 지금 |
|---|---|---|
| `mesh` | 메쉬를 손으로 고치기: 엣지 흐름 정리, 이름 붙인 점으로 모양 바꾸기, 설계에서 쿼드 만들기 | 됨 |
| `make` | 새로 만들기 | 아직 명령 없음 |
| `weathering` | 사용과 날씨의 세월 입히기 | 아직 명령 없음 |
| `texture` | 모델에 표면 입히기 | 아직 명령 없음 |

## mesh 칸

### comb: 엣지 흐름 정리

쿼드 메쉬의 점을 옮겨 선이 매끄럽게 흐르게 하고, 참고 모델의 표면에 붙여 둡니다. 면은 늘리거나 줄이지 않습니다.
그래픽카드가 있으면 거기서, 없으면 CPU에서 계산합니다.

<p align="center">
  <img src="docs/images/comb.png" alt="왼쪽은 면이 고르지 않은 물병, 오른쪽은 같은 면을 다듬은 물병" width="80%">
</p>

### mold: 이름 붙인 점으로 모양 바꾸기

이름 붙인 점을 옮기면 둘레의 표면이 따라갑니다. 완성된 토폴로지를 같은 종류의 다른 모델에 맞추기도 합니다.

<p align="center">
  <img src="docs/images/mold.png" alt="물병, 그리고 주둥이를 앞과 위로 당긴 같은 물병" width="80%">
</p>

### knit: 설계에서 쿼드 만들기

어떤 점, 선, 영역이 있어야 하는지 적고, 참고 모델의 그림에서 점을 찍습니다. knit가 영역을 쿼드로 채웁니다. 구멍을
메우고, 면의 줄을 넣거나 빼는 일도 합니다.

<p align="center">
  <img src="docs/images/knit.png" alt="물병 스캔에 찍은 도안과, 그 도안으로 짠 사각 면 1,008개" width="80%">
</p>

## 설치

[Rust](https://rustup.rs/) 최신 안정판과 C 컴파일러가 필요합니다(윈도우에서는 Rust가 어차피 요구하는 MSVC 빌드 도구의
것).

```bash
cargo install --git https://github.com/inonego-game/modelique
```

modelique는 윈도우에서 만들고 씁니다. 다른 시스템은 시험하지 않았습니다. 그래픽카드는 Vulkan, Direct3D 12, Metal로
씁니다.

[Blender](https://www.blender.org/download/) 5.2는 선택입니다. `.blend` 파일에만 필요하고, 그것을 읽거나 쓰는 명령이
뒤에서 실행합니다. 환경 변수 `MODELIQUE_BLENDER`, `config.toml`의 `[tools] blender`, `PATH`, 기본 설치 폴더의 차례로
찾습니다.

## 빠른 시작

`scan.glb`를 보고 만든 리토폴로지 `retopo.obj`를 정리합니다.

```bash
modelique open retopo.obj --source scan.glb --into w
modelique render --work w

modelique mesh select all --around 0 --rings 999 --work w --state 2
modelique mesh comb tidy --region all --work w --state 3
modelique render --region all --compare --work w

modelique check --work w
modelique save --out retopo_tidy.obj --work w
```

`render`는 그린 그림의 경로를 알려 줍니다. 모든 답은 `state <n>`으로 끝나고, 바꾸는 명령은 그 번호를 `--state`로
받습니다. 결과가 마음에 들지 않으면 마지막 번호로 `modelique undo`를 실행합니다.

`all`은 0번 점에 이어진 모든 것을 고릅니다. 구멍이 있는 메쉬는 구멍부터 정리하고 선이 꺾여야 하는 점을 알려 주세요.
[mesh-comb.md](references/mesh-comb.md)에 설명이 있습니다. 메쉬 객체가 여럿인 파일은 파트 여럿으로 열리며, 그때는
`--part`로 어느 것인지 적습니다.

## 파일

| 파일 | `open`과 `save` | `import`, 참고 모델 |
|---|---|---|
| `.blend` (Blender 필요) | 됨 | 됨 |
| `.glb` | 됨 | 됨 |
| `.obj` | 됨 | 됨 |
| `.npz` | 됨 | 됨 |
| `.gltf`, `.ply` | | 됨 |

- 파일은 통째로 열리고, 메쉬 객체마다 파트가 됩니다.
- `save`는 연 형식으로, 그 파일을 바탕으로 씁니다. 그래서 modelique가 가져오지 않은 것은 남습니다. `export`는 새 `.glb`,
  `.obj`, `.blend`를 씁니다.
- `.obj`에는 셰이프 키와 웨이트가 없고 `.glb`는 삼각형을 담습니다. 이것들이 중요하면 `.blend`를 쓰세요.
- 처음에 메쉬가 없으면 `mesh new <이름> --source scan.glb`로 빈 파트에서 시작해 `knit`로 채웁니다.
- `.fbx` 같은 다른 형식은 위의 형식으로 먼저 내보냅니다.

## AI 에이전트와 함께 쓰기

이 저장소는 스킬이기도 합니다. [SKILL.md](SKILL.md)가 에이전트에게 각 명령을 언제 어떻게 쓰는지 알려 줍니다. 에이전트의
스킬 폴더에 클론하고 거기서 빌드하세요. Claude Code라면:

```bash
git clone https://github.com/inonego-game/modelique "$HOME/.claude/skills/modelique"
cd "$HOME/.claude/skills/modelique"
cargo build --release
```

Codex는 `$HOME/.agents/skills/modelique`를 씁니다.

## 명령

| 명령 | 하는 일 |
|---|---|
| `open` | 파일을 새 작업 폴더에 열기. 고쳐서 다시 저장할 대상 |
| `import` | 모델을 재료로 들이기 |
| `save`, `export` | 연 파일에 변경을 담아 쓰기, 새 파일 쓰기 |
| `status`, `undo` | 폴더에 있는 것, 마지막 단계 되돌리기 |
| `symmetry` | 파트의 좌우를 똑같이 지키기 |
| `render` | 모델을 PNG로 그리기 |
| `check` | 나쁜 면과 엣지 세기 |
| `daemon status`, `daemon stop` | 그래픽카드를 열어 두는 프로세스 |
| `mesh select`, `list`, `lock`, `unlock` | 자리에 이름 붙이기, 목록, 잠그기, 풀기 |
| `mesh source`, `new`, `front` | 점을 붙여 둘 모델, 빈 파트, 앞쪽 |
| `mesh mirror` | 반쪽 파트를 온전하게 만들기 |
| `mesh cut`, `check` | 엣지에 점 넣기, 검사(참고 모델과의 비교도) |
| `mesh comb check`, `keep`, `tidy` | 고르지 않은 엣지 흐름 찾고 고르기 |
| `mesh mold mark`, `measure`, `move`, `fit` | 점 찍기, 재기, 모양 바꾸기, 다른 모델에 맞추기 |
| `mesh knit load`, `plan`, `mark`, `fill` | 설계에서 면 만들기 |
| `mesh knit set`, `add` | 줄 수 늘리고 줄이기, 선을 따라 줄 넣기 |

`modelique --help`는 명령 목록을, `modelique mesh --help`는 칸의 명령을 보여 줍니다. 모든 명령이 `--help`와 `--json`을
받습니다.

## 문서

| 문서 | 내용 (영어) |
|---|---|
| [SKILL.md](SKILL.md) | 작업 순서, 상태 번호, 대칭, 열기, 보기 |
| [mesh.md](references/mesh.md) | 파트, 참고 모델, 선택, 잠금, 검사, 저장 |
| [mesh-comb.md](references/mesh-comb.md) | 엣지 흐름 정리 |
| [mesh-mold.md](references/mesh-mold.md) | 모양 바꾸기, 다른 모델에 맞추기 |
| [mesh-knit.md](references/mesh-knit.md) | 면 만들기, 줄 바꾸기 |

## 알아 둘 것

- modelique는 엣지가 어디로 갈지 정하지 않습니다. 사용자나 에이전트가 정하고, 그림을 보고 결과를 판단합니다.
- `comb`는 선 중간의 극점처럼 틀린 배치는 고치지 못합니다. 면을 먼저 바꾸세요.
- 대칭은 켜기 전에는 꺼져 있고, 거울 모디파이어는 읽지 않습니다. 반쪽은 `mesh mirror`로 온전하게 만듭니다.
- 새 면과 점에는 UV, 웨이트, 셰이프 키가 없을 수 있습니다. 없이 남는 것은 `save`가 알려 줍니다.

## 라이선스

[MIT](LICENSE)
