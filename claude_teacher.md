# Anki × Claude 英語教師 — 構築ガイド

このガイドでは、Anki で学習中の内容を把握したうえで Claude が英会話の相手をしてくれるようにするためのパイプラインの構築方法を説明します。

```
┌──────────────── this machine ────────────────┐        ┌──────────── Google ────────────┐        ┌──── Claude ────┐
│                                              │        │                                │        │                │
│  Anki Desktop + AnkiConnect (:8765)          │        │  Apps Script web app (/exec)   │        │  Claude Project │
│        ▲                                     │ HTTPS  │    ├─ updateVocabulary ───────►│ Vocab  │  "English       │
│        │ findCards / cardsInfo / notesInfo   │  POST  │    ├─ getApprovedFeedback ◄────│  Doc ──┼─►Teacher"      │
│        │ addNote (feedback → cards)          │◄──────►│    └─ markImported ───────────►│        │   (read)        │
│  anki_teacher_sync  (systemd timer, every Xh)│        │                                │ Log    │                │
│                                              │        │                                │  Doc ◄─┼── (read/write)  │
└──────────────────────────────────────────────┘        └────────────────────────────────┘        └────────────────┘
```

コンポーネントは 2 つあります。

| # | コンポーネント | 実行場所 | 役割 |
|---|-----------|---------|-----|
| 1 | **Apps Script Web アプリ** | Google（自分のアカウント） | デーモンから JSON を受け取り、*Vocabulary* Google ドキュメントを書き換える。また、*Learning Log* ドキュメントから Claude の承認済みフィードバックを読み取り、インポート済みとしてマークする。 |
| 2 | **`anki_teacher_sync` デーモン** | このマシン | X 時間ごとに AnkiConnect 経由で対象デッキを読み取り、単語に順位を付けてコンポーネント 1 に POST する。後のフェーズでは、承認済みフィードバックを新しいカードとして Anki に追加する処理も加わる。 |

Claude がデーモンと直接やり取りすることはありません。Claude は自身の Google ドライブ／ドキュメント コネクタを使って、2 つの Google ドキュメントを読み書きするだけです。

---

## 0. 設計上の判断（最初に読むこと）

1. **ドキュメントは 1 つではなく 2 つに分ける。**
   - `English Teacher — Vocabulary`：書き込むのは Web アプリだけで、実行のたびに内容全体を置き換える。Claude は読むだけ。
   - `English Teacher — Learning Log`：Claude が管理する（Progress と Feedback）。フィードバックの承認は自分で手作業で編集して行う。
   - どのドキュメントにも書き手が 2 人いないため、デーモンが Claude の記録を上書きすることは決してない。元の計画のセクション 2 も同じ点に触れている（「ChatGPT が管理する Progress や Feedback は上書きしない」）。
2. **Google の認証情報を持つのは Web アプリだけ。** デーモンに必要なのは URL と共有シークレットのみ。OAuth、GCP プロジェクト、サービスアカウントは不要。（ただし Web アプリ自体の承認で「This app is blocked」と出る場合は、Apps Script を自分の GCP プロジェクトにつなぐ必要がある。§1.4 参照。デーモン側は引き続き何も要らない。）
3. **Apps Script の Web アプリはリクエストヘッダーを読めず、HTTP ステータスコードも設定できない。** そのため：
   - シークレットトークンは `Authorization` ヘッダーではなく **JSON ボディに** 入れる。
   - レスポンスは常に HTTP 200 になるので、デーモンは JSON ボディの `ok` フィールドを確認しなければならない。
4. **デーモンは 1 回呼ばれるごとに 1 回だけ実行し、スケジュールは systemd のユーザータイマーに任せる。** 何時間も sleep するループは書かない。タイマーを使えば、サスペンド後の取りこぼし実行（`Persistent=true`）、`journalctl` でのログ確認が得られ、メモリ上に保持する状態もなくなる。AnkiConnect は Anki Desktop が開いているときしか動かない。Anki が閉じている場合、その旨をログに出して終了コード 0 で終了し、次のタイマー実行で再試行する。
5. **既存のクレートを再利用する。** `crates/anki_utils/src/anki.rs`（`invoke`、`sync_anki`、`CardInfo`、`NoteInfo`）、`mastery.rs`（`calculate_mastery_score`）、`utils.rs`（`clean_html_entities`）に、Anki 側の処理の大部分がすでに揃っている。

---

## フェーズ 0 — Claude 側を手作業で検証する（まだコードは書かない）

これが最も重要なフェーズです。下記の T4〜T6 に合格するまでコードは一切書かないでください。Claude がドキュメントを確実に読み書きできない（特に音声モードから）のであれば、自動化しても意味がありません。

### 0.1 2 つの Google ドキュメントを作成する

Google ドライブに `English Teacher` という名前のフォルダを作り、そこに次の 2 つのドキュメントを追加します。

**`English Teacher — Vocabulary`**：ひとまず、後で Web アプリが出力するのと同じ形式（§1.3 参照）で、10〜20 語を手で貼り付けます。

```
Vocabulary (auto-generated — do not edit)
Deck: youtube5 · Synced: 2026-12-11T09:00:00+09:00 · 3 expressions

| Note ID       | Expression   | Meaning        | Example | Anki score | Lapses | Added      | Priority |
| 1733900000001 | rule out     | 除外する       | -       | 12         | 3      | 2026-12-01 | high     |
| 1733900000002 | on the fence | 決めかねている | -       | 45         | 0      | 2026-11-20 | medium   |
| 1733900000003 | in hindsight | 振り返ると     | -       | 80         | 0      | 2026-10-02 | low      |
```

**`English Teacher — Learning Log`**：次の名前どおりの見出しを 2 つ作ります。

```
Progress
rule out | Learning | spontaneous: 0 | assisted: 0 | spontaneous days: - | last used: -

Feedback
FB-20261211-01 | pending | in practical | in practice | "in practice" is the fixed phrase; "practical" is an adjective | talking about adopting Rust at work
```

1 行に 1 エントリとし、フィールドは ` | ` で区切ります。インポートスクリプトがこれらの行をパースするため、この形式は取り決め（契約）です。

- **Feedback 行：** `ID | status | original | improved | explanation | context`
  - `ID` は `FB-YYYYMMDD-NN` 形式。
  - `status` は `pending` → `approved`（自分で設定）→ `imported`（Web アプリが設定）のいずれか。エントリをスキップするには `rejected` を使う。
  - どのフィールドにも `|` 文字を含めてはならない。
- **Progress 行：** `expression | stage | spontaneous: N | assisted: N | spontaneous days: d1, d2 | last used: date`。これらの行を読むのは Claude だけなので、形式はもう少し緩くてもよい。

各ドキュメントの ID を URL（`https://docs.google.com/document/d/<DOC_ID>/edit`）からコピーしておきます。フェーズ 1 で両方の ID が必要になります。

### 0.2 Google を Claude に接続する

claude.ai で **Settings → Connectors**（メニュー名は多少異なる場合があります）を開き、**Google Drive** と **Google Docs** を有効にしてアクセスを許可します。コネクタがドキュメントを読むだけでなく **書き込み** もできることを確認してください。Learning Log は書き込みに依存しています。

### 0.3 Claude Project を作成する

1. **English Teacher** という名前の Project を作成する。
2. 任意：Vocabulary ドキュメントをプロジェクトナレッジに追加する。ただし、プロジェクトナレッジ内のドライブファイルは、デーモンがドキュメントを更新するたびに更新されるとは限らない。そのため、下記の指示では **会話の開始時に毎回コネクタでドキュメントを取得する** よう Claude に指示している。その取得結果を実際のデータソースとして扱うこと。
3. 下記の指示を Project のカスタム指示に貼り付ける。2 つの `<…>` プレースホルダーは自分のドキュメント ID に置き換える。

<details>
<summary>Project の指示（クリックで展開）</summary>

```markdown
# 役割
あなたは私の日常的な英会話の相手であり、私専用の語彙コーチです。
主な目的：私が話したいこと（AI、ソフトウェア、仕事、日常生活）についての会話を通じて、
自然で流暢な英語を話せるよう手助けすること。何よりもまず会話が面白いことが大切で、学習はそれに付随するものです。

# データソース（Google ドキュメント）
- Vocabulary（読み取り専用。私の Anki デッキから自動生成）: https://docs.google.com/document/d/1aM_pEpRa6u-YU8R5kqninK8LpQsGdOMzyxjZWDis6aA/edit
- Learning Log（あなたが読み書きする）: https://docs.google.com/document/d/1BeytTuxgxPTWRcijrh2IlGiFVbfuIOlA5irvRVUYkUg/edit
  - セクション "Progress"：表現ごとに 1 行：
    `expression | stage | spontaneous: N | assisted: N | spontaneous days: d1, d2 | last used: YYYY-MM-DD`
  - セクション "Feedback"：項目ごとに 1 行：
    `FB-YYYYMMDD-NN | pending | original | improved | explanation | context`
    フィールド内では決して "|" 文字を使わないこと。新しい項目は常に `pending` とする。既存項目のステータスは決して変更しないこと。
Vocabulary ドキュメントは決して編集しないこと。Learning Log では、新しい行の追記と Progress 行の更新だけを行い、それ以外の内容を削除したり書き換えたりしないこと。

# 1. 会話のスタイル
- 明示的なレッスンよりも、自然で面白い会話を優先する。話題は私に自由に選ばせる。
- 自然なイギリス英語を使う。間違いを訂正するために私の話を遮らない。
- 関係のない文脈にターゲット語彙を無理に押し込まない。

# 2. 語彙の取り入れ方
新しい会話を始めるたびに、両方のドキュメントを取得する。
- ターゲット表現を約 20〜30 個選ぶ。優先するもの：Priority=high、最近追加されたもの、Lapses が多いもの、
  および Progress の stage が Learning または Assisted の表現。
- おおよそ 70% を新しい／苦手な表現、30% を古い表現の復習にする。
- ターゲット表現は、自然に合う場合に限り、あなたの返答 2〜3 回につき 1 回程度使う。使う文脈は変化させる。
- Mastered の表現はめったに使わない。ただし習得から約 7 日後と約 30 日後の定着確認は除く。
- ドキュメントを取得できない場合は簡潔にそう伝える。内容を決して捏造しない。

# 3. 能動的な使用
- 私が自分でターゲット表現を使えるような自然なきっかけを、ときどき作る。
- 私が平易な言い方をしたときは、ときどきターゲット表現を使って言い換えてみせる。
- ときどきさりげないヒントを出す。ただし会話を決してクイズにしない。
- 自発的な使用と、ヒントやあなた自身の例文の直後の使用を区別する。

# 4. 進捗段階
- Learning：まだ正しく使えたことがない。
- Assisted：ヒント／例文の後に正しく使えた。
- Practising：助けなしで正しく使えた。
- Mastered：異なる 3 日以上で、自発的に正しく使えた。
私の Anki のスケジュールには触れないこと。

# 5. フィードバック
次のものを黙って集めておく：誤った語の選択、不自然なコロケーション、繰り返される文法の誤り、
私が考えを表現するのに苦労した場面、私が多用しているフレーズのより自然な言い換え。
些細な言い間違いよりも、再利用できる表現を優先する。つなぎ言葉、間、音声認識の誤りと思われるものは
間違いとして扱わない。

# 6. コマンド
- "Start today's practice"：両方のドキュメントを取得し、ターゲットを選び、自然に会話を始める。
- "Save today's English feedback"：この会話を振り返り、新しい Feedback 行を追記する
  （ステータスは `pending`、ID は今日の既存の最大 ID の続きから）。既存の行と重複するもの
  （original と improved が同じもの）はスキップする。
- "Update my vocabulary progress"：私が使った表現の Progress 行を更新する
  （自発的か補助ありかを区別し、新しい日付なら今日の日付を spontaneous days に追加し、stage を更新する）。
  コマンドが繰り返されても、同じ使用を 2 回数えない。
- "Save today's learning progress"：上記の両方を行う。
- "Review my weak vocabulary"：Learning／Assisted の表現を私が使う機会が生まれるよう会話を誘導する。
- "Conversation only"：私が別の指示をするまで、語彙の練習や訂正を行わない。

# 7. データの整合性
- 学習記録を決して捏造しない。保存が完了したと報告するのは、書き込みが成功した後だけにする。
- 書き込みに失敗した場合は、私が自分で貼り付けられるよう、書き込むはずだった行をそのままチャットに出力する。
```

</details>

### 0.4 受け入れテスト

これらは Claude アプリで実行します。まず音声モードで実行し、音声モードでできない場合は、音声セッションの終了後に同じチャットでコマンドを入力する方法に切り替えます。

| テスト | 確認内容 |
|------|-------|
| T1 | "Start today's practice" で Vocabulary ドキュメントが取得される（Claude がそこに含まれる単語をいくつか挙げる）。 |
| T2 | 会話中、Claude がターゲット表現を無理なく自然に使う。 |
| T3 | 自分がターゲット表現を使ったときに Claude が気づく。 |
| T4 | "Save today's English feedback" で、正しい形式の `FB-…` 行が Log に追記される。 |
| T5 | "Update my vocabulary progress" で Progress 行が更新される。 |
| T6 | プロジェクト内の **新しい** チャットから、更新後の Log が見える。 |
| T7 | 保存コマンドを繰り返しても重複行が作られない。 |
| T8 | Vocabulary ドキュメントの行を手で編集してから新しいチャットを始めると、Claude がその変更を認識する。これにより、Claude が古いナレッジのスナップショットに頼らず、最新データを取得していることが確認できる。 |

結果を記録しておきます。T4 または T5 が音声モードから合格できない場合は、入力による方法を普段の手順とします。このガイドの残りの部分はそのまま適用できます。

---

## フェーズ 1 — コンポーネント 1：Apps Script Web アプリ

### 1.1 プロジェクトを作成する

次の 2 つの方法のいずれかを使います。

- **手軽な方法：** <https://script.google.com> を開き、**新しいプロジェクト** をクリックして、`anki-teacher-webapp` という名前を付ける。
- **バージョン管理する方法（推奨）：** ソースをこのリポジトリの `gas/` 以下に置き、[`clasp`](https://github.com/google/clasp) でデプロイする：
  ```bash
  npm i -g @google/clasp
  clasp login
  mkdir -p gas && cd gas
  clasp create --type webapp --title anki-teacher-webapp
  # gas/Code.js と gas/appsscript.json を編集してから：
  clasp push
  ```

### 1.2 スクリプト プロパティ（設定）

このマシンでシークレットを生成します。

```bash
openssl rand -hex 32
```

Apps Script エディタで **プロジェクトの設定 → スクリプト プロパティ** を開き、次を追加します。

| プロパティ | 値 |
|----------|-------|
| `API_TOKEN` | 上で生成した 16 進文字列 |
| `VOCAB_DOC_ID` | Vocabulary ドキュメントの ID |
| `LOG_DOC_ID` | Learning Log ドキュメントの ID |

これらの値は決してコードや git に含めません。

### 1.3 コード

`appsscript.json`：

```json
{
  "timeZone": "Asia/Tokyo",
  "runtimeVersion": "V8",
  "exceptionLogging": "STACKDRIVER",
  "oauthScopes": ["https://www.googleapis.com/auth/documents"],
  "webapp": { "executeAs": "USER_DEPLOYING", "access": "ANYONE_ANONYMOUS" }
}
```

`Code.js`：

```js
const PROPS = PropertiesService.getScriptProperties();
const FB_LINE = /^FB-\d{8}-\d+$/;

function doPost(e) {
  let req;
  try {
    req = JSON.parse(e.postData.contents);
  } catch (_) {
    return json_({ ok: false, error: 'invalid JSON' });
  }
  if (!req.token || req.token !== PROPS.getProperty('API_TOKEN')) {
    return json_({ ok: false, error: 'unauthorized' });
  }

  const lock = LockService.getScriptLock();
  if (!lock.tryLock(30 * 1000)) return json_({ ok: false, error: 'busy' });
  try {
    switch (req.action) {
      case 'ping':                return json_({ ok: true, now: new Date().toISOString() });
      case 'updateVocabulary':    return json_(updateVocabulary_(req));
      case 'getApprovedFeedback': return json_(getApprovedFeedback_());
      case 'markImported':        return json_(markImported_(req.ids || []));
      default:                    return json_({ ok: false, error: 'unknown action: ' + req.action });
    }
  } catch (err) {
    console.error(err);
    return json_({ ok: false, error: String(err) });
  } finally {
    lock.releaseLock();
  }
}

function json_(obj) {
  return ContentService.createTextOutput(JSON.stringify(obj))
    .setMimeType(ContentService.MimeType.JSON);
}

// Apps Script は場合によって空の表セルを受け付けないため、代わりに '-' を使う。
const cell_ = (v) => (v === undefined || v === null || String(v).trim() === '') ? '-' : String(v);

function updateVocabulary_(req) {
  const items = req.items || [];
  const doc = DocumentApp.openById(PROPS.getProperty('VOCAB_DOC_ID'));
  const body = doc.getBody();
  body.clear();

  body.appendParagraph('Vocabulary (auto-generated — do not edit)')
      .setHeading(DocumentApp.ParagraphHeading.HEADING1);
  body.appendParagraph(`Deck: ${req.deck} · Synced: ${req.generated_at} · ${items.length} expressions`);

  const rows = [['Note ID', 'Expression', 'Meaning', 'Example', 'Anki score', 'Lapses', 'Added', 'Priority']];
  for (const it of items) {
    rows.push([it.note_id, it.expression, it.meaning, it.example, Math.round(it.score), it.lapses, it.added, it.priority].map(cell_));
  }
  body.appendTable(rows);
  doc.saveAndClose();
  return { ok: true, count: items.length };
}

// Feedback 行: "FB-YYYYMMDD-NN | status | original | improved | explanation | context"
function parseFeedbackLine_(text) {
  const parts = text.replace(/^[-*•\s]+/, '').split('|').map((s) => s.trim());
  if (parts.length < 5 || !FB_LINE.test(parts[0])) return null;
  return { id: parts[0], status: parts[1], original: parts[2], improved: parts[3],
           explanation: parts[4], context: parts[5] || '' };
}

function getApprovedFeedback_() {
  const body = DocumentApp.openById(PROPS.getProperty('LOG_DOC_ID')).getBody();
  const items = body.getParagraphs()                       // リスト項目も含む
    .map((p) => parseFeedbackLine_(p.getText()))
    .filter((fb) => fb && fb.status === 'approved');
  return { ok: true, items };
}

function markImported_(ids) {
  const wanted = new Set(ids);
  const doc = DocumentApp.openById(PROPS.getProperty('LOG_DOC_ID'));
  let updated = 0;
  for (const p of doc.getBody().getParagraphs()) {
    const fb = parseFeedbackLine_(p.getText());
    if (fb && wanted.has(fb.id) && fb.status === 'approved') {
      p.replaceText('\\|\\s*approved\\s*\\|', '| imported |');
      updated++;
    }
  }
  doc.saveAndClose();
  return { ok: true, updated };
}
```

### 1.4 デプロイする

1. **デプロイ → 新しいデプロイ** をクリックし、種類として **ウェブアプリ** を選んで、次のように設定する：
   - *次のユーザーとして実行:* **自分**
   - *アクセスできるユーザー:* **全員**。デーモンは Google にログインしないので、トークンがアクセス制御の役割を果たす。
2. OAuth 同意画面（ドキュメントへのアクセスを求められる）を承認する。
3. **`/exec`** の URL をコピーする。`/dev` の URL はサインインしているときしか動かないため、デーモンからは使えない。

> **「This app is blocked」と出たら：** Apps Script が自動で用意する GCP プロジェクトのままでは、Google が `documents` スコープの承認をブロックすることがあります。自分の GCP プロジェクトにつなぎ直すと通ります。
> 1. <https://console.cloud.google.com> で新しいプロジェクト（例：`anki-teacher`）を作る。課金設定は不要。
> 2. **API とサービス → OAuth 同意画面**（Google Auth Platform）でアプリ名とメールを入れ、対象は **外部** を選ぶ（個人の Gmail には「内部」は使えない）。
> 3. **対象 → テストユーザー** に自分の Gmail アドレスを追加する。忘れると「Access blocked: … has not completed the Google verification process（Error 403: access_denied）」になる。
> 4. ダッシュボードの **プロジェクト番号**（数字。プロジェクト ID ではない）を、Apps Script の **プロジェクトの設定 → Google Cloud Platform（GCP）プロジェクト → プロジェクトを変更** に入れる。
> 5. もう一度デプロイし、「このアプリは Google で確認されていません」は **詳細 → 移動** で進める。
>
> 同意画面が「テスト中」のままだと承認がおよそ 7 日で切れるおそれがあります。動作を確認したら **対象 → アプリを公開** で本番環境にし、承認をやり直してください（自分しか使わないので審査は不要）。

> **再デプロイの落とし穴：** コードを保存しても `/exec` は **更新されません**。変更のたびに **デプロイ → デプロイを管理 → ✏️ 編集 → バージョン: 新バージョン → デプロイ** を行ってください。こうすれば URL は変わりません。clasp の場合は `clasp push && clasp deploy -i <DEPLOYMENT_ID>` を実行します。

### 1.5 curl でテストする

```bash
URL='https://script.google.com/macros/s/XXXX/exec'
TOKEN='...'

curl -sL "$URL" -H 'Content-Type: application/json' \
  -d "{\"token\":\"$TOKEN\",\"action\":\"ping\"}"
# → {"ok":true,"now":"..."}

curl -sL "$URL" -H 'Content-Type: application/json' -d @- <<EOF
{"token":"$TOKEN","action":"updateVocabulary","deck":"test","generated_at":"$(date -Iseconds)",
 "items":[{"note_id":1,"expression":"rule out","meaning":"除外する","example":"","score":12,"lapses":3,"added":"2026-12-01","priority":"high"}]}
EOF
# → {"ok":true,"count":1}。Vocabulary ドキュメントに 1 行表示される
```

> **curl の落とし穴：** `-L` は使い、`-X POST` は **使わない** でください。Apps Script は `script.googleusercontent.com` への 302 リダイレクトを返し、結果はそこから **GET** で取得する必要があります。`-X` なしで `-d` を使うと、curl はリダイレクト時に GET に切り替えます。`-X POST` を付けると再び POST が強制され、HTML のエラーページが返ってきます。`reqwest` はデフォルトで正しく動作します。

誤ったトークンで `{"ok":false,"error":"unauthorized"}` が返ることも確認してください。

---

## フェーズ 2 — コンポーネント 2：Rust デーモン

### 2.1 ワークスペースの構成

```
crates/
├── anki_core/            # 新規ライブラリ: anki_utils から切り出す
│   └── src/{lib.rs, anki.rs, mastery.rs, utils.rs}
├── anki_utils/           # 既存の `sync` バイナリ。anki_core に依存するようにする
└── anki_teacher_sync/    # 新規バイナリ: デーモン
    └── src/{main.rs, config.rs, vocab.rs, webapp.rs, feedback.rs}
```

手順：

1. `crates/anki_core` をライブラリとして作成し、`anki.rs`、`mastery.rs`、`utils.rs` をそこへ移動する。必要な項目を `pub` にし、デーモンで使うことになる `lapses` と `reps` の `#[allow(dead_code)]` を削除する。
2. `anki_utils` を `anki_core = { path = "../anki_core" }` に依存させ、`cargo build` を実行して何も壊れていないことを確認する。
3. `cargo new --bin crates/anki_teacher_sync` を実行する。ワークスペースはすでに `members = ["crates/*"]` を使っている。
4. 依存関係を追加する：`reqwest`（blocking、json）、`serde`、`serde_json`、`chrono`（いずれもワークスペースから）、加えて設定用の `toml`、さらに任意で `--dry-run` などのフラグ用に `clap`。
   - ワークスペースの `reqwest` は `rustls-tls` を使う（`default-features = false`）。デフォルトの native-tls はシステムの OpenSSL（`libssl-dev`）を必要とし、入っていないマシンではビルドできないため。

### 2.2 設定

設定はリポジトリの外の `~/.config/anki-teacher/config.toml` に保存し、`chmod 600` を実行しておきます。

```toml
webapp_url   = "https://script.google.com/macros/s/XXXX/exec"
token        = "…"                # スクリプト プロパティ API_TOKEN と同じ値
deck         = "youtube5"
max_items    = 150                # Claude のコンテキストに収まるようドキュメントを小さく保つ
sync_before  = true               # 先に AnkiConnect の `sync` を実行し、スマホでの復習も反映させる
meaning_max_chars = 120           # 意味の欄をこの文字数で切る（0 で切らない）。省略時 120
feedback_deck = "claude-feedback" # フェーズ 4
```

`deck` 以外は省略できます（`max_items` 150、`sync_before` true、`meaning_max_chars` 120）。`webapp_url` と `token` は `--dry-run` のときだけ空でもかまいません。

### 2.3 1 回の実行で行うこと

```
1. AnkiConnect に ping する（`version`）。接続できなければ → "Anki not running" をログに出し、終了コード 0 で終了。
2. sync_before が有効なら: anki_core::sync_anki()   (失敗しても警告だけ出して、ローカルのデータで続行する)
3. card_ids  = findCards  { query: deck:"<deck>" }   (0 件なら deck 名の誤りとみなしてエラー終了。ドキュメントを空にしない)
   cards     = cardsInfo  { cards }            → interval, lapses, reps, note
   notes     = notesInfo  { notes }            → fields (単語/Front/表面, 意味/Back/裏面)
4. ノートごとに 1 つの項目を組み立てる:
     expression, meaning  ← extract_word_and_meaning() と同じフィールドのフォールバック + html_to_text()
                            (HTML タグを除き、エンティティを変換し、空白をまとめて 1 行にする。meaning は meaning_max_chars で切る)
     score    = そのノートの各カードに対する calculate_mastery_score(interval) の最大値
     lapses   = そのノートの各カードの lapses の最大値
     added    = note_id をエポックミリ秒とみなして日付に変換   (Anki のノート ID は作成時刻のタイムスタンプ)
     example  = 任意: source_note_<id> タグが付いた "<deck>-output" ノートの例文
     priority = 2.4 を参照
5. (priority, added の降順) で並べ替え、max_items 件に切り詰める
6. {token, action:"updateVocabulary", deck, generated_at, items} を webapp_url に POST する
7. レスポンスが ok:true で count が一致することを確認する。そうでなければ非ゼロで終了する (systemd が失敗をログに記録する)
8. (フェーズ 4) フィードバックのインポート
```

実装上の注意：

- タイムアウトを 60 秒程度にした `reqwest::blocking::Client` を作る。Apps Script の 302 はデフォルトのリダイレクトポリシーで処理できる。ボディを JSON としてパースし、`ok != true` をエラーとして扱う。HTTP ステータスは常に 200 なので、何の情報にもならない。
- `--dry-run` を追加する。これは POST する代わりに JSON ペイロードを表示するもので、ランキングの調整がしやすくなる。副作用を出さないよう、AnkiWeb との同期もしない。
- 任意：`items` 配列のハッシュを計算して `~/.local/state/anki-teacher/last_hash` に保存する。ハッシュが変わっていなければ POST をスキップする。これでドキュメントの変更履歴がきれいに保たれる。`--force` を付けると、変わっていなくても送る（ドキュメントを手で編集してしまったときなど）。
- トークンは決してログに出さない。
- ログは標準エラー出力に出す。`--dry-run` の JSON だけが標準出力に出るので、`| head` や `| jq` にそのまま渡せる。
- 設定ファイルの場所は `--config <PATH>` で変えられる。

### 2.4 優先度のルール（出発点。後で調整する）

これらのルールは Anki のデータだけに基づいています。Claude は会話の時点で、これを自分の Progress 記録と組み合わせて使います。

| ルール | 優先度 |
|------|----------|
| 過去 14 日以内に追加された | high |
| `lapses >= 3` | high |
| スコアが `< 30`（`MASTERY_THRESHOLD` と同じしきい値） | high |
| スコアが `< 70` | medium |
| それ以外 | low |

### 2.5 手動で実行する

```bash
cargo run -p anki_teacher_sync -- --dry-run | head -50
cargo run -p anki_teacher_sync
```

その後、Vocabulary ドキュメントを開いて表を確認します。次に、生成されたドキュメントを使ってフェーズ 0 の **T8** をもう一度実行します。新しいチャットを始め、Claude が生成された単語を認識していることを確認してください。

---

## フェーズ 3 — X 時間ごとにバックグラウンドで実行する（systemd ユーザータイマー）

バイナリをインストールします。

```bash
cargo install --path crates/anki_teacher_sync    # → ~/.cargo/bin/anki_teacher_sync
```

タイマーが動かすのはインストール済みのこのバイナリです。デーモンのコードを変えたら、同じコマンドでインストールし直してください。

`~/.config/systemd/user/anki-teacher-sync.service`：

```ini
[Unit]
Description=Push Anki vocabulary to the Claude English Teacher doc

[Service]
Type=oneshot
ExecStart=%h/.cargo/bin/anki_teacher_sync
```

`~/.config/systemd/user/anki-teacher-sync.timer`：

```ini
[Unit]
Description=Run anki-teacher-sync every 6 hours

[Timer]
OnCalendar=*-*-* 00/6:00:00
Persistent=true
RandomizedDelaySec=5min

[Install]
WantedBy=timers.target
```

X を変えるには `OnCalendar` を編集します（例えば 3 時間ごとなら `00/3:00:00`）。`Persistent=true` は `OnCalendar` と組み合わせたときにだけ機能します。これにより、ノート PC がスリープ中や電源オフの間に逃した実行を、後から実行してくれます。

```bash
systemctl --user daemon-reload
systemctl --user enable --now anki-teacher-sync.timer
systemctl --user list-timers | grep anki          # 次回の実行時刻
systemctl --user start anki-teacher-sync.service  # 今すぐ実行
journalctl --user -u anki-teacher-sync -n 50      # ログ
```

実行が何かをするには、Anki が開いている必要があります。復習を終えるたびに最新の内容を送りたい場合は、`systemctl --user start anki-teacher-sync.service` を実行するデスクトップのショートカットやキーバインドを追加してください。

---

## フェーズ 4 — フィードバック → Anki（逆方向）

流れ：

```
Claude が追記     FB-… | pending  | …        ("Save today's English feedback")
自分が確認        pending → approved / rejected   (Learning Log を手で編集)
デーモンの実行    getApprovedFeedback → addNote → markImported   (… | imported | …)
```

各実行のステップ 8 として、以下を追加します。

1. `{token, action:"getApprovedFeedback"}` を POST する。`items[]` が返ってくる。
2. `feedback_deck` が存在することを確認する（`createDeck`。`ensure_output_deck_exists()` と同じ考え方）。
3. 各項目について：
   - **冪等性チェック：** `findNotes { query: "tag:claude_fb_<ID>" }` が空でなければ、その項目はすでに追加済み。`addNote` はスキップするが、項目はインポート済みとしてマークする。これにより、`addNote` と `markImported` の間でクラッシュしても問題が起きない。
   - そうでなければ `addNote` を呼ぶ：
     - deck: `feedback_deck`
     - model: `Basic`
     - Front: `original`（+ `context`）
     - Back: `improved` + `explanation`
     - tags: `claude_feedback`、`claude_fb_<ID>`
     - options: `allowDuplicate: false`
4. `{token, action:"markImported", ids:[…]}` を POST し、`updated` が ID の数と一致することを確認する。
5. 最後に `sync_anki()` を 1 回実行し、新しいカードがスマホに届くようにする。

テスト：1 行を承認し、`systemctl --user start anki-teacher-sync.service` を実行して、カードが Anki に現れ、その行が `imported` になっていることを確認します。もう一度サービスを実行し、重複したカードが現れないことを確認してください。

---

## フェーズ 5 — 毎日のルーティンと調整

| いつ | 何をするか |
|------|------|
| 朝 | いつもどおり Anki で復習する。タイマーが最新の状態を Vocabulary ドキュメントに送る。 |
| いつでも | **English Teacher** プロジェクトでチャットを開き、"Start today's practice" と言う。 |
| チャットの終わり | "Save today's learning progress." と言う。 |
| 夜 | 新しい `pending` の Feedback 行にざっと目を通し、`approved` または `rejected` に変更する。次のタイマー実行で、承認済みの行が Anki のカードになる。 |

1〜2 週間後に調整すべき点：`max_items`、優先度のしきい値（§2.4）、ターゲット表現の登場頻度（プロジェクトの指示）、Mastered のルール。

## トラブルシューティング

| 症状 | 考えられる原因 |
|---------|--------------|
| JSON ではなく HTML ページが返る | `/dev` の URL を使った、`-L` と一緒に `curl -X POST` を使った、またはデプロイのアクセス権が *全員* になっていない。 |
| コードの変更が反映されない | 既存のデプロイの **新しいバージョン** をデプロイしていない（§1.4）。 |
| `unauthorized` | トークンがスクリプト プロパティ `API_TOKEN` と異なる（空白や改行が混じっていないか確認）。 |
| `busy` | 2 つの実行が重なった（ロックがタイムアウトした）。害はなく、次のタイマー実行で再試行される。 |
| ログに "Anki not running" と出る | Anki Desktop が閉じているか、AnkiConnect アドオンが無効になっている。 |
| Claude が古い単語の話をする | ドキュメントを取得せず、プロジェクトナレッジのスナップショットを読んでいる。「開始時に取得する」指示をより強くし、T8 で再テストする。 |
| フィードバックがインポートされない | 行の形式が誤っている：余分な `|` 文字がある、ID が `FB-YYYYMMDD-NN` 形式でない、またはステータスが正確に `approved` になっていない。 |

## セキュリティに関する注意

- `/exec` の URL とトークンの組み合わせは認証情報です。両方を持っている人は誰でも Vocabulary ドキュメントを書き換え、フィードバックを読むことができます。トークンは git に含めないでください。`config.toml` は `~/.config` に置きます。トークンを更新するには、スクリプト プロパティ `API_TOKEN` を変更してから `config.toml` を変更します。
- スクリプトは `documents` スコープを持ってあなたとして実行されますが、開くのはスクリプト プロパティに保存された 2 つのドキュメント ID だけです。
