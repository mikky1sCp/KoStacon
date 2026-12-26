# KoStacon v0.1.0 — приватный блокчейн с обязательной конфиденциальностью

KoStacon — учебно-демонстрационный, но полностью рабочий приватный блокчейн-узел на Rust:
Ristretto255 stealth-адреса, Pedersen-обязательства, 64-битные range-доказательства,
linkable ring signatures (bLSAG-RCT), key images, P2P-синхронизация, PoW-майнинг,
mempool, SQLite-персистентность, встроенный кошелёк и JSON-RPC 2.0 поверх HTTP/1.1.

> **Только для разработки и исследований. Не аудировано. Не использовать с реальной ценностью.**
> `wallet.json` хранит seed в открытом виде — защищайте каталог данных средствами ОС/шифрованием диска.

Транзакции **не имеют прозрачного режима**: в `Transaction` нет полей суммы, отправителя или
получателя. В блокчейне и в RPC-ответах о цепи видны только публичные криптографические данные:
one-time stealth-ключи, обязательства, зашифрованные 8-байтовые суммы, range-доказательства,
кольцевые подписи и key images. Расшифровка доступна только кошельку с view/spend-ключами.

---

## 1. Быстрый старт

Требуется стабильный Rust (edition 2021). Команды ниже используют `--offline`
(зависимости уже есть в локальном кэше Cargo); если кэша нет — уберите `--offline`.

```bash
# Все тесты (unit + storage + end-to-end)
cargo test --offline --workspace --all-targets

# Сборка демона
cargo build --offline --release -p kostacon-node --bin kostacond
```

### Два узла вручную

```powershell
# Терминал 1 — узел A (майнер)
.\target\debug\kostacond.exe --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081

# Терминал 2 — узел B, подключается к A
.\target\debug\kostacond.exe --datadir node-b --listen 127.0.0.1:18090 --rpc 127.0.0.1:18091 --seed 127.0.0.1:18080
```

Linux/macOS: `./target/debug/kostacond --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081`.
Опции: `--datadir`, `--listen`, `--rpc`, `--seed/--peer/--connect` (повторяемые, можно через запятую),
`--help`, `--version`. RPC-сервер слушает `POST /`, `GET /health`, `OPTIONS /`.

### Пример RPC (curl)

```bash
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"getinfo","params":[]}'

# Адрес майнера и 9 блоков
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":2,"method":"getnewaddress","params":[]}'
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":3,"method":"generateblocks","params":[9]}'

# Баланс: 250 KST доступно (coinbase высот 1..5) и 200 KST незрелых (высоты 6..9)
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":4,"method":"getbalance","params":[]}'

# Адрес получателя на узле B
curl -s http://127.0.0.1:18091/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":5,"method":"getnewaddress","params":[]}'

# Приватная транзакция: 20 KST (2000000000 atomic), комиссия по умолчанию 0.01 KST
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":6,"method":"sendtoaddress","params":{"to":"kst1<...>","amount":2000000000}}'

# Через минуту: B синхронизировал блок, его баланс = 20 KST (2000000000 atomic)
curl -s http://127.0.0.1:18091/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":7,"method":"getbalance","params":[]}'
```

Для двухшагового сценария (`createtransaction` → `sendrawtransaction`) и программы на Rust
см. раздел [RPC](#8-json-rpc) и [приватную транзакцию](#9-приватная-транзакция-пошагово).

---

## 2. Архитектура

Workspace из семи крейтов; транспорт и RPC — только стандартная библиотека, без async-рантайма:

| Крейт | Ответственность |
|---|---|
| `kostacon-crypto` | Ristretto255: stealth-выходы, Pedersen, range proof, bLSAG-RCT, key images, coinbase proof, адреса |
| `kostacon-core` | Типы (`Block`, `Transaction`, `ChainState`), консенсус (`ConsensusEngine`, `Sha256Pow`), валидация, mempool, merkle, трейты `Storage` |
| `kostacon-storage` | `SqliteStorage` (bundled SQLite): блоки, транзакции, каноническая цепь, outputs, key images, meta |
| `kostacon-wallet` | Детерминированный кошелёк, сканирование outputs, баланс, сборка приватных транзакций, `wallet.json` |
| `kostacon-net` | TCP P2P: кадры `4-byte BE length + JSON`, handshake, gossip, синхронизация по высоте и по хешу |
| `kostacon-rpc` | JSON-RPC 2.0 поверх HTTP/1.1, батчи, CORS, `/health`, клиентские хелперы `call_http*` |
| `kostacon-node` | `NodeService` (состояние цепи, fork choice, майнинг, mempool, API), `NodeRpcBackend`, `rpc_format`, genesis, бинарь `kostacond` |

### Диаграмма компонентов

```text
                         ┌──────────────────────────────┐
   JSON-RPC client ────► │  kostacon-rpc: RpcServer      │  POST /  (JSON-RPC 2.0, batch)
   (curl / call_http)    │  trait RpcBackend             │  GET /health, OPTIONS /
                         └──────────────┬───────────────┘
                                        │ call(method, params)
                         ┌──────────────▼───────────────┐
                         │  NodeRpcBackend               │  rpc_format: только публичные поля
                         │  (kostacon-node)              │  hex-сериализация точек/подписей/доказательств
                         └──────────────┬───────────────┘
                                        │
        ┌───────────────────────────────▼────────────────────────────────┐
        │                        NodeService                             │
        │  chain DB (in-memory)          mempool (in-memory)             │
        │   blocks / work / orphans       Mempool::add / rebuild          │
        │   active_chain / ChainState     key images + txids              │
        │  mining: build block → PoW → import → broadcast                │
        │  wallet: seed → scan → balance → build_transaction            │
        │  chain API: submit_transaction, import_block, get_block*,      │
        │             scan_outputs, find_transaction, ...                │
        └───────┬──────────────────┬────────────────────┬────────────────┘
                │                  │                    │
     ┌──────────▼───────┐  ┌───────▼────────┐  ┌────────▼──────────────┐
     │ kostacon-core    │  │ kostacon-net   │  │ kostacon-storage      │
     │ validation.rs    │  │ Network        │  │ SqliteStorage         │
     │ consensus.rs     │  │  seed-only TCP │  │  blocks / transactions│
     │ builder.rs       │  │  FrameReader   │  │  canonical / outputs  │
     │ mempool.rs       │  │  NodeApi impl  │  │  key_images / meta    │
     └──────────┬───────┘  └───────┬────────┘  └────────┬──────────────┘
                │                  │                    │
     ┌──────────▼───────┐          ▼                    ▼
     │ kostacon-crypto  │   TCP peers (seed list)   chain.sqlite (WAL)
     │ stealth, ring,   │
     │ range, coinbase, │      ┌──────────────────────────────────────┐
     │ commitment, keys │      │ kostacon-wallet (внутри node)         │
     └──────────────────┘      │ Wallet: seed → (a_i, b_i) → kst1...   │
                               │ scan_blocks / balance /              │
                               │ build_transaction (ring 4, range)    │
                               └──────────────────────────────────────┘
```

### Поток данных

1. **Транзакция**: кошелёк выбирает доступные выходы (coinbase зреет 5 блоков), строит
   входы с re-randomized обязательствами и кольцами размера 4, выходы получателю и сдачу,
   скрытую комиссию; `NodeService::submit_transaction` валидирует по текущему состоянию и
   mempool, затем рассылает `NewTx` пирам.
2. **Блок**: `mine_blocks` берёт coinbase (subsidy по высоте) + транзакции mempool,
   строит merkle root, подбирает nonce (SHA-256, ведущие нули), импортирует блок,
   пересобирает `ChainState`, сохраняет в SQLite и рассылает `NewBlock`.
3. **Синхронизация**: handshake `Version` (chain_id, height, tip); отстающий узел шлёт
   `GetBlocks { from_height, limit }` (батчи по 64); неизвестный родитель → orphan +
   `GetBlock { hash }`; fork choice — по суммарной работе, при равенстве — меньший хеш.
4. **Персистентность**: `save_block` пишет блок и его транзакции; `set_canonical_chain`
   в одной SQLite-транзакции перестраивает `canonical`, `outputs`, `key_images` и `meta`
   (chain_id, tip_hash, tip_height). Mempool после рестарта не сохраняется.

---

## 3. Криптография и приватность

Обозначения: `G` — базообразующая Ristretto255, `H = hash_to_point("KoStacon/generator/H/v1")`
(генератор без известного дискретного логарифма по основанию `G`), `Hs(domain, m)` — хеш в
скаляр по модулю `l`, `Hp(P) = hash_to_point("KoStacon/key-image/v1", P)`.

| Что скрывается | Примитив | Формулы / где хранится |
|---|---|---|
| Получатель | Stealth-адрес + ECDH | Адрес `(A=aG, B=bG)` в тексте `kst1‖hex(A)‖hex(B)`. Для каждого выхода `i`: `R = rG` (`tx_pub_key`, один на транзакцию); `shared_i = rA = aR`; `s_i = Hs("KoStacon/stealth/v1", shared_i‖i)`; `P_i = s_iG + B` (`stealth_pub`); `x_i = s_i + b` (знает только получатель) |
| Сумма выхода | Pedersen commitment | `blind_i = Hs("KoStacon/blind/v1", shared_i‖i)`; `C_i = v_iG + blind_iH` (`commitment`) |
| Сумма в трафике/блоке | XOR-маска ECDH | `mask_i = H256("KoStacon/amount/v1", shared_i‖i)[0..8]`; `enc_amount = LE64(v_i) ⊕ mask_i` (8 байт). Получатель сверяет `C_i = v_iG + blind_iH` и отвергает несоответствие |
| Границы суммы | 64-битное range-доказательство | `RangeProof { bit_commitments[64], bits[64] }`: битовая декомпозиция `C = Σ 2^i C_i`, для каждого бита дизъюнктивное Schnorr-OR-доказательство «`C_i` — 0 или 1». Доказывает `0 ≤ v < 2^64` |
| Отправитель | Linkable ring signature | Кольцо из 4 выходов (1 реальный + 3 decoy, все разблокированы). `C_in = C_real + dH` (свежее re-randomization, `d = y' − y_real`); подпись доказывает при одном скрытом индексе `π`: `P_π = xG`, `I = x·Hp(P_π)`, `C_in − C_π = dH`. Формат: `c0`, `s[4]`, `t[4]` — 320 байт на вход |
| Двойная трата | Key image | `I = x·Hp(P)`; публикуется во входе и обязан быть уникальным среди цепи, mempool и входов транзакции |
| Баланс стоимости | Гомоморфизм Pedersen | `Σ C_in = Σ C_out + C_fee` в группе |
| Комиссия | Скрытое обязательство + range proof | `C_fee = fee·G + blind_fee·H`; `fee_range_proof` доказывает, что `C_fee − MIN_FEE·G` — обязательство к значению из `[0, 2^64)`, т.е. `fee ≥ MIN_FEE`. Комиссия сжигается, поэтому coinbase выплачивает только subsidy |
| Coinbase | Confidential coinbase proof | `C = subsidy·G + yH`; Schnorr-доказательство знания `y` для `C − subsidy·G` относительно `H`, привязанное к `(height, commitment, tx_pub_key, r)`. Не дает майнеру печатать лишние монеты |

Проверка комиссии и баланса в `validation.rs`: для каждого входа проверяется ring-подпись
над `sighash` (включающим все входы/выходы/обязательства), для каждого выхода и для
`C_fee − MIN_FEE·G` — range proof, затем групповая проверка баланса. Все проверки обязательны;
прозрачных полей в структурах нет.

### Что публично, а что скрыто

| Публично в блоке / RPC | Скрыто (никогда не попадает в цепь/RPC цепи) |
|---|---|
| one-time `stealth_pub` выхода | адрес получателя `(A, B)` и `kst1...` |
| `commitment` выходов, `fee_commitment` | суммы (`amount`, `fee`), сдача |
| `enc_amount` (8 байт XOR) | blinding-факторы `blind_i`, `blind_fee` |
| `range_proof`, `fee_range_proof` | view/spend-ключи и seed кошелька |
| `tx_pub_key`, `key_image`, `ring` (outpoints) | реальный индекс входа в кольце |
| `signature` (`c0`, `s`, `t`) | индекс адреса кошелька, отправитель |

---

## 4. Структура проекта

```text
KoStacon/
├── Cargo.toml                     # workspace (7 крейтов), зависимости зафиксированы
├── Cargo.lock
├── genesis.json                   # встроенный генезис-блок (47 КБ, compact JSON)
├── README.md
└── crates/
    ├── kostacon-crypto/
    │   └── src/
    │       ├── lib.rs             # реэкспорты, consts
    │       ├── hash.rs            # hash_to_scalar, hash_to_point, генераторы G/H, hex
    │       ├── keys.rs            # Address (kst1 + hex(A) + hex(B))
    │       ├── stealth.rs         # derive_output, recover_output_view/_with_spend
    │       ├── commitment.rs      # Commitment (Pedersen), add/sub/rerandomize
    │       ├── range.rs           # RangeProofScheme, BitDecompositionRangeProof
    │       ├── ring.rs            # bLSAG-RCT, key image, sign/verify/linkability
    │       ├── coinbase.rs        # CoinbaseProof (prove/verify)
    │       └── error.rs
    ├── kostacon-core/
    │   └── src/
    │       ├── lib.rs
    │       ├── params.rs          # экономика, лимиты, сложность
    │       ├── types.rs           # Transaction, TxInput, TxOutput, Block, BlockHeader, ChainState
    │       ├── encode.rs          # каноническое кодирование txid/sighash/header hash
    │       ├── merkle.rs          # merkle root
    │       ├── consensus.rs       # trait ConsensusEngine, Sha256Pow, retarget
    │       ├── state.rs           # ChainState::from_blocks
    │       ├── validation.rs      # validate_coinbase / regular tx / block / genesis
    │       ├── builder.rs         # сборка coinbase и блока
    │       ├── mempool.rs         # Mempool (add, rebuild, remove_included)
    │       ├── storage.rs         # trait Storage
    │       └── error.rs
    ├── kostacon-storage/
    │   ├── src/lib.rs             # SqliteStorage
    │   └── tests/sqlite.rs        # персистентность, reorg, атомарный откат
    ├── kostacon-wallet/
    │   ├── src/lib.rs             # Wallet, OwnedOutput, Balance, build_transaction
    │   └── examples/make_genesis.rs # генерация genesis.json
    ├── kostacon-net/
    │   └── src/
    │       ├── lib.rs
    │       ├── protocol.rs        # Message, encode_frame, FrameReader, тесты
    │       └── network.rs         # Network: accept/connect, handshake, broadcast, sync
    ├── kostacon-rpc/
    │   └── src/lib.rs             # RpcServer, trait RpcBackend, call_http_raw/call_http
    └── kostacon-node/
        ├── src/
        │   ├── main.rs            # бинарь kostacond (CLI, сборка узла)
        │   ├── lib.rs             # библиотека узла
        │   ├── genesis.rs         # include_str!("genesis.json"), DEV_FOUNDER_SEED_HEX
        │   ├── service.rs         # NodeService + impl NodeApi
        │   ├── rpc_backend.rs     # NodeRpcBackend (JSON-RPC методы)
        │   └── rpc_format.rs      # приватно-безопасная сериализация блоков/транзакций
        └── tests/integration.rs   # сквозной сценарий: два узла, sync, майнинг, приватная tx,
                                   # double-spend, range proof, рестарт, RPC-приватность
```

---

## 5. Ключевые интерфейсы и трейты

```rust
// kostacon-crypto/src/range.rs — сменное range-доказательство (Bulletproofs подключается здесь)
pub trait RangeProofScheme {
    type Proof: Clone;
    fn prove(value: u64, blind: &Scalar, commitment: &Commitment)
        -> Result<Self::Proof, CryptoError>;
    fn verify(commitment: &Commitment, proof: &Self::Proof) -> bool;
}
// v0.1.0: BitDecompositionRangeProof { type Proof = RangeProof; }

// kostacon-core/src/consensus.rs — сменный PoW-движок
pub trait ConsensusEngine: Send + Sync {
    fn name(&self) -> &'static str;
    fn initial_difficulty_bits(&self) -> u32;
    fn expected_difficulty_bits(&self, parent_chain: &[BlockHeader]) -> u32;
    fn block_work(&self, difficulty_bits: u32) -> u128;
    fn verify_pow(&self, header: &BlockHeader) -> bool;
    fn mine(&self, header: &mut BlockHeader) -> Result<(), CoreError>;
}
// v0.1.0: Sha256Pow

// kostacon-core/src/storage.rs — абстракция хранилища
pub trait Storage: Send + Sync {
    fn load_all_blocks(&self) -> Result<Vec<Block>, CoreError>;
    fn load_tip_hash(&self) -> Result<Option<Hash32>, CoreError>;
    fn save_block(&self, block: &Block) -> Result<(), CoreError>;
    fn set_canonical_chain(&self, blocks: &[Block]) -> Result<(), CoreError>; // атомарно
    fn get_meta(&self, key: &str) -> Result<Option<String>, CoreError>;
    fn set_meta(&self, key: &str, value: &str) -> Result<(), CoreError>;
}
// v0.1.0: SqliteStorage

// kostacon-net/src/network.rs — колбэки узла для сети
pub trait NodeApi: Send + Sync {
    fn local_version(&self) -> VersionMessage;
    fn on_peer_connected(&self, remote: &VersionMessage) -> Vec<Message>;
    fn on_message(&self, message: Message) -> Vec<Message>;
    fn on_peer_disconnected(&self);
}
// NodeService реализует NodeApi; Network ничего не знает о цепи напрямую.

// kostacon-rpc/src/lib.rs — транспорт-независимый бэкенд RPC
pub trait RpcBackend: Send + Sync {
    fn call(&self, method: &str, params: Value) -> Result<Value, RpcError>;
}
// NodeRpcBackend реализует RpcBackend поверх Arc<NodeService>.

// kostacon-wallet — основные вызовы
impl Wallet {
    pub fn from_seed(seed: [u8; 32]) -> Self;
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CoreError>;
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), CoreError>;
    pub fn allocate_address(&mut self) -> (u32, Address);
    pub fn secrets_at(&self, index: u32) -> (Scalar /*view*/, Scalar /*spend*/);
    pub fn scan_blocks(&self, blocks: &[Block], spent_key_images: &HashSet<[u8; 32]>)
        -> Vec<OwnedOutput>;
    pub fn balance(&self, blocks: &[Block], spent_key_images: &HashSet<[u8; 32]>,
                   next_height: u64) -> Balance;
    pub fn build_transaction(
        &self, blocks: &[Block], state: &ChainState, to: &Address,
        amount: u64, fee: Option<u64>, next_height: u64,
    ) -> Result<Transaction, CoreError>;
}

// kostacon-core/src/validation.rs — чистые функции проверки
pub fn validate_coinbase(tx: &Transaction, height: u64, expected_subsidy: u64) -> Result<(), CoreError>;
pub fn validate_regular_transaction(
    tx: &Transaction, state: &ChainState,
    chain_key_images: &HashSet<[u8; 32]>,
    mempool_key_images: &HashSet<[u8; 32]>,
    next_height: u64,
) -> Result<(), CoreError>;
pub fn validate_block(block: &Block, parent_chain: &[BlockHeader],
                      state: &ChainState, engine: &dyn ConsensusEngine) -> Result<(), CoreError>;
```

---

## 6. Консенсус, экономика и параметры

| Параметр | Значение |
|---|---|
| Единицы | atomic `u64`, 1 KST = 100 000 000 atomic (8 знаков) |
| Начальная субсидия | 50 KST; халвинг каждые 100 000 блоков; предел ≈ 10 000 000 KST |
| Зрелость coinbase | 5 блоков: coinbase высоты `h` имеет `unlock_height = h + 5` |
| Комиссия | `MIN_FEE = 1 000 000` atomic = 0.01 KST; по умолчанию и минимум; сжигается |
| Размер кольца | 4 (1 реальный + 3 decoy), фиксирован в v0.1.0 |
| Лимиты | ≤ 16 входов, ≤ 16 выходов, ≤ 256 транзакций в блоке, ≤ 1000 блоков за `generateblocks` |
| PoW | SHA-256 от канонического заголовка; начальная сложность 12 ведущих нулевых бит |
| Retarget | каждые 10 блоков, ±1 бит, целевой интервал 2 с, диапазон [4, 32] бит |
| Fork choice | максимальная суммарная работа; при равенстве — лексикографически меньший hash |
| Время | допустимое отклонение timestamp нового tip в будущее ≤ 120 с; монотонность по предку |
| Genesis | `timestamp = 1 767 225 600`; hash `000342a472994f8358a04c10de5bf2d326fafc06d6bf8062fc48c420b1241dd1` |
| Рынок комиссий | отсутствует: комиссия сжигается, coinbase получает только subsidy (см. ограничения) |

Genesis содержит одну coinbase-транзакцию на 50 KST в stealth-выход основателя (публичный
тестовый seed `[0x42; 32]`, `DEV_FOUNDER_SEED_HEX` в `genesis.rs`); она тратится с высоты 5.
Сгенерировать genesis заново: `cargo run --offline -p kostacon-wallet --example make_genesis -- genesis.json`
(изменит chain_id всей сети — все узлы должны использовать один и тот же `genesis.json`).

---

## 7. P2P-протокол

Кадр: 4 байта big-endian длины + JSON (`serde`), максимум 64 МиБ. Сообщения:
`Version`, `GetBlocks`, `Blocks`, `GetBlock`, `Block`, `NewBlock`, `NewTx`.
Подключения только к seed-пирам (автообнаружения нет); исходящий коннектор переподключается.

* Handshake: обе стороны шлют `Version { protocol, chain_id, height, tip, listen_addr, agent }`;
  несовпадение `protocol`/`chain_id` → разрыв.
* Догоняющий узел запрашивает `GetBlocks` от `height+1` (батч 64), при получении полного
  батча продолжает; неизвестный родитель → orphan + `GetBlock { hash }`.
* `NewBlock`/`NewTx` — лавинная рассылка с дедупликацией по hash/txid; принятая транзакция
  ретранслируется дальше.
* Чтение сокета неблокирующее, сборка кадров через `FrameReader` (терпима к разрывам TCP и
  таймаутам); запись — под мьютексом пира с дедлайном. Это устраняет рассинхронизацию потока
  на Windows, где таймаут `SO_RCVTIMEO` посреди кадра необратимо ломает позицию чтения.

---

## 8. JSON-RPC

Транспорт: `POST /` (одиночный или batch-запрос JSON-RPC 2.0), `GET /health` → `200 ok`,
`OPTIONS /` (CORS). Лимит запроса 32 МиБ. Ошибки: `-32602` неверные параметры, `-32601`
метод не найден, `-32001` не найдено, `-32010` транзакция отклонена валидацией/mempool,
`-32012` ошибка кошелька, `-32013` блок/консенсус, `-32000` внутренняя ошибка.

### Обязательные методы

| Метод | Параметры | Результат |
|---|---|---|
| `getblockcount` | `[]` | высота active tip (`u64`) |
| `getblock` | `[height \| hash \| "latest", verbosity?]` или `{height\|hash, verbosity?}` | `verbosity=0` — hex JSON «сырого» блока; `1` (по умолч.) — заголовок + `txids`/`transactions`; `2` — полные публичные транзакции |
| `getrawtransaction` | `[txid, verbose?]` или `{txid, verbose?}` | `verbose=true` (по умолч.) — публичная транзакция + `block_height`, `block_hash`, `confirmations`, `in_mempool`; `false` — hex JSON «сырой» транзакции; ищет в цепи (от новых к старым), затем в mempool |
| `sendrawtransaction` | `[tx]`, где `tx` — объект, JSON-строка или hex(JSON) | `txid` hex; ошибка `-32010` с причиной при отказе |
| `getbalance` | `[]` | `{total, available, immature, spent, *_kst, unit}` в atomic |
| `getnewaddress` | `[]` | новый адрес `kst1...` (индекс инкрементируется, кошелёк сохраняется на диск) |
| `scanoutputs` | `{view_key, spend_key?, address?, from_height?}` или `[view_key, spend_key?, address?, from_height?]` | массив `{txid, output_index, height, amount, coinbase, spent, address_index?, key_image?}`; без `spend_key` вернутся только распознанные выходы с `spent: null, key_image: null`; при несоответствии `view_key` и `address` — ошибка |

Примечания:

* `sendrawtransaction` принимает обе формы: «форматированную» (из `createtransaction` /
  `getrawtransaction`, где точки — hex-строки) и «сырую» serde-форму (байты — массивы чисел).
  Возможны все три варианта параметра: объект, JSON-строка, hex-строка с JSON внутри.
* `getrawtransaction`/`getblock` возвращают только публичные поля. Приватные ключи и суммы
  отсутствуют; `scanoutputs` — единственный RPC, возвращающий расшифрованные `amount`/`address_index`,
  и он требует явного view-ключа (и spend-ключа для `key_image`/`spent`).
* `getrawtransaction` с `verbose=false` и `getblock` с `verbosity=0` кодируют «сырую» serde-форму
  (без производных полей вроде `txid`); txid вычисляется из тела.

### Вспомогательные методы

| Метод | Параметры | Назначение |
|---|---|---|
| `generateblocks` / `generatetoaddress` | `[count, address?]` или `{count, address?}` | смайнить до 1000 блоков на адрес кошелька (по умолчанию последний) или указанный; вернуть массив hash |
| `createtransaction` / `createrawtransaction` | `{to, amount, fee?}` или `[to, amount, fee?]` (`amount`, `fee` в atomic) | собрать и вернуть публичную JSON-форму транзакции без отправки |
| `sendtransaction` | то же | собрать, принять в mempool, разослать; вернуть `txid` |
| `sendtoaddress` | то же | синоним `sendtransaction` |
| `getaddresses` | `[]` | `[{index, address}]` |
| `getwalletoutputs` | `[]` | расшифрованные владельцем выходы: `{txid, output_index, height, amount, coinbase, spent, key_image, address_index, unlock_height}` |
| `getwalletinfo` | `[]` | баланс + `address_count`, предупреждение о plaintext-кошельке |
| `getpeers` | `[]` | `{count, peers:[{id, addr, listen_addr, height, tip, outbound}]}` |
| `getinfo` / `getblockchaininfo` | `[]` | высота, tip, chain_id, сложность, engine, mempool, peers, баланс, параметры приватности/консенсуса |
| `getbestblockhash` | `[]` | hash tip |
| `getblockhash` | `[height]` | hash блока на высоте |
| `getblockheader` | `[height \| hash]` | заголовок без транзакций |
| `getmempoolinfo` | `[]` | `{size, txids}` |
| `getrawmempool` | `[]` | `[txid]` |
| `ping` | `[]` | `"pong"` |
| `help` | `[]` | список методов |

### Примеры

```bash
# Одиночный вызов
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"getblockcount","params":[]}'
# {"jsonrpc":"2.0","id":1,"result":10}

# Batch
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '[{"jsonrpc":"2.0","id":1,"method":"getblockcount","params":[]},
       {"jsonrpc":"2.0","id":2,"method":"getbestblockhash","params":[]}]'
```

Двухшаговый сценарий с `sendrawtransaction` (Rust, через публичный хелпер крейта `kostacon-rpc`):

```rust
use serde_json::json;
use kostacon_rpc::call_http;

let url = "http://127.0.0.1:18081/";
let tx = call_http(url, "createtransaction",
    json!({"to": "kst1<адрес B>", "amount": 2_000_000_000u64}))?;
// tx — приватно-безопасная JSON-форма (hex-поля), ровно как в getrawtransaction.
let txid = call_http(url, "sendrawtransaction", json!([tx]))?;
println!("txid = {txid}");
```

Варианты `sendrawtransaction`:

```bash
# a) hex(JSON) строкой (JSON должен быть в UTF-8; удобно из Rust: hex_encode(&serde_json::to_vec(&tx)?))
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":7,"method":"sendrawtransaction","params":["7b2276657273696f6e223a312c..."]}'

# b) объект (публичная JSON-форма из createtransaction / getrawtransaction)
curl -s http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":8,"method":"sendrawtransaction","params":[{"txid":"...","version":1,"coinbase":false,"coinbase_height":null,"inputs":[...],"outputs":[...],"fee_commitment":"...","fee_range_proof":{...},"tx_pub_key":"...","coinbase_proof":null}]}'
```

Пример ответа `getbalance` (после 9 смайненных блоков):

```json
{
  "total": 45000000000, "available": 25000000000, "immature": 20000000000, "spent": 0,
  "total_kst": "450.00000000", "available_kst": "250.00000000",
  "immature_kst": "200.00000000", "spent_kst": "0.00000000",
  "unit": "atomic (1 KST = 100000000 atomic)"
}
```

---

## 9. Приватная транзакция пошагово

Сценарий из `crates/kostacon-node/tests/integration.rs` (выполняется на реальных TCP/HTTP/SQLite).
Ниже — те же шаги вручную; суммы в atomic (1 KST = 100 000 000).

1. **A: адрес и 9 блоков.** `getnewaddress` → `addrA`; `generateblocks [9]` → высота 9.
   B (запущен с `--seed` A) синхронизирует 9 блоков: `getblockcount` = 9, `getbestblockhash`
   совпадает с A. Баланс A: `available = 25 000 000 000` (5 × 50 KST, coinbase высот 1..5),
   `immature = 20 000 000 000` (высоты 6..9), `spent = 0`.
2. **B: адрес получателя.** `getnewaddress` → `addrB`.
3. **A: две конкурирующие транзакции.**
   `createtransaction {"to": addrB, "amount": 2000000000}` → `tx1` (20 KST, комиссия по
   умолчанию 0.01 KST, сдача 29.99 KST на адрес индекса 0 кошелька A).
   `createtransaction {"to": addrB, "amount": 1500000000}` → `tx2` (15 KST) — тратит тот же
   coinbase, поэтому `inputs[0].key_image` у `tx1` и `tx2` **одинаков**, а `txid` и
   `tx_pub_key` различаются. Обе транзакции: 1 вход, кольцо из 4 outpoints, 2 выхода
   (получатель + сдача; порядок выходов случайный), `fee_commitment` и `fee_range_proof`.
4. **Отправка `tx1`.** `sendrawtransaction [hex(JSON(tx1))]` → `txid1`. Через P2P `NewTx`
   транзакция попадает в mempool B (`getmempoolinfo.size = 1`).
5. **Double spend в mempool.** `sendrawtransaction [tx2]` на A → ошибка `-32010`
   `invalid transaction: input 0: key image already spent (double spend rejected)`. Mempool
   не изменился. Повторная отправка того же `tx1` → `-32010 ... already in mempool`.
6. **Блок 10.** `generateblocks [1]` на A: coinbase (50 KST на адрес A) + `tx1`. B
   синхронизирует блок 10; у B `available = 2 000 000 000` (20 KST, `OwnedOutput` с
   расшифрованной суммой), у A `available = 27 999 000 000` (5 зрелых coinbase + сдача
   29.99 KST), `immature = 20 000 000 000`, `spent = 5 000 000 000` (потраченный coinbase).
7. **Double spend в цепи.** `sendrawtransaction [tx2]` снова отклоняется: key image уже в
   `ChainState.key_images`. `getrawtransaction [txid1]` показывает `block_height = 10`,
   `confirmations = 1`, `in_mempool = false`.
8. **Битые range proof.** Новая валидная `tx3` (`createtransaction`). Поменять бит в
   `outputs[0].range_proof.bits[0].s0` → `sendrawtransaction` даёт `-32010` с
   `range proof failed`. Поменять бит в `fee_range_proof.bits[0].s0` → `fee range proof failed`.
   Mempool остаётся пустым.
9. **Приватность RPC.** В `getrawtransaction` (verbose), `getblock` (verbosity 2),
   `createtransaction` нет полей `amount`, `value`, `address`, `recipient`, `sender`, `to`,
   `from`, `blinding`, `view_key`, `spend_key`, `seed`, `secret`; в JSON нет подстрок
   `addrA`, `addrB`, `2000000000`, `2999000000`, `20000000000`.
10. **Рестарт A.** Остановить процесс, снова открыть тот же `datadir`: высота 10, тот же tip,
    баланс, адрес и key image на месте (SQLite: 11 блоков, 13 outputs, 1 key image); `tx2`
    по-прежнему отклоняется как double spend. Затем майнинг блока 11 и синхронизация B.
11. **Рестарт B.** Высота 11, баланс 20 KST, `scanoutputs` с view+spend ключами B находит
    выход `tx1` (`amount = 2000000000`, `spent = false`, `key_image` = ...), `confirmations = 2`.

### `scanoutputs`

```bash
# Только просмотр (нужен view key и явный адрес; spend key не нужен)
curl -s http://127.0.0.1:18091/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":20,"method":"scanoutputs","params":{"view_key":"<hex view secret>","spend_key":"<hex spend secret>","address":"kst1...","from_height":0}}'
```

Ответ — массив вида:

```json
[{"txid":"8b83...","output_index":0,"height":11,"amount":2000000000,"coinbase":false,
  "spent":false,"address_index":0,"key_image":"3020..."}]
```

Без `spend_key` возвращаются только распознанные outputs с `"spent":null,"key_image":null`
(и в этом режиме `address` обязателен). Если `address` не передан, но задан `spend_key`, адрес
выводится из пары ключей. Несовпадение ключей и адреса — ошибка `-32012`.
View/spend-секреты можно получить из кошелька: `Wallet::load("node-b/wallet.json")?.secrets_at(0)`
и закодировать `encode_secret` (hex 32 байта). Через RPC секреты не выдаются.

---

## 10. Кошелёк и хранилище

**Кошелёк.** `wallet.json`: `{version, seed[32], next_index, warning}` — seed и счётчик в
открытом виде. Детерминированные ключи для индекса `i`:
`a_i = Hs("KoStacon/wallet/v1", "KoStacon/wallet/view/v1" ‖ seed ‖ le32(i) ‖ le32(counter))`,
`b_i = Hs("KoStacon/wallet/v1", "KoStacon/wallet/spend/v1" ‖ seed ‖ le32(i) ‖ le32(counter))`
(counter увеличивается только при нулевом скаляре, см. `derive_secret` в
`kostacon-wallet/src/lib.rs`).
Адрес `i`: `kst1‖hex(a_iG)‖hex(b_iG)`. Сканирование: для каждого выхода и каждого индекса
кошелька вычисляется `shared = a_i·R`, ожидаемый `P`, при совпадении расшифровывается сумма
и проверяется `C = vG + blind·H`. Баланс: `available` — выходы с `unlock_height ≤ next_height`
и не потраченные; `immature` — заблокированные coinbase; `spent` — потраченные владельцем
(по key image). Сборка транзакции: выбираются крупнейшие доступные выходы (до 16), пока
хватает на `amount + fee`; для каждого входа — кольцо из 4 случайных разблокированных выходов
(реальный + 3 decoy), re-randomized commitment, подпись; выходы получателя и сдачи (если
есть) перемешиваются случайно; сдача идёт на адрес индекса 0.

**SQLite** (`chain.sqlite`, WAL, `synchronous=NORMAL`):

| Таблица | Содержимое |
|---|---|
| `meta` | `schema_version`, `chain_id`, `tip_hash`, `tip_height` |
| `blocks` | все известные блоки (канонические и боковые ветви): `hash`, `height`, `parent_hash`, `data` (JSON) |
| `transactions` | тела транзакций по `(block_hash, tx_index)` |
| `canonical` | активная цепь `height → hash` |
| `outputs` | выходы активной цепи: `txid`, `idx`, `stealth_pub`, `commitment`, `height`, `coinbase`, `unlock_height` (потраченные остаются как decoys) |
| `key_images` | потраченные key images активной цепи: `key_image`, `txid` |

`set_canonical_chain` удаляет и заново наполняет `canonical`/`outputs`/`key_images` и
обновляет `meta` в одной транзакции; ошибка (например, разрыв высот) откатывает всё.
При старте `NodeService::open` загружает блоки и tip из БД, перестраивает состояние и
проверяет/инициализирует genesis.

---

## 11. Тестирование

```bash
cargo test --offline --workspace --all-targets
```

| Крейт / тест | Что проверяет |
|---|---|
| `kostacon-crypto` (10) | stealth roundtrip и приватность для чужого кошелька; Pedersen; 64-битный range proof (валидный/невалидный, свежая randomness); ring signature (подпись, подмена, linkability, скрытие индекса); coinbase proof |
| `kostacon-core` (4) | сложность/retarget/leading-zero predicate; merkle root; майнинг заголовка |
| `kostacon-net` (3) | сборка кадра из побайтовых чтений, несколько кадров подряд, отказ при нулевой/огромной длине, blocking `read_frame` |
| `kostacon-node` unit (1) | встроенный `genesis.json` валиден, coinbase, round-trip хеша |
| `kostacon-node` integration (1) | полный сценарий из раздела 9: два узла, sync 9 блоков, приватная tx, double-spend в mempool и цепи, битые output/fee range proof, `scanoutputs` (view-only / view+spend / positional / from_height), приватность RPC, рестарт A и B с SQLite и кошельком, повторный double-spend после рестарта, майнинг и sync блока 11 |
| `kostacon-rpc` (1) | JSON-RPC одиночный/батч, ошибки, HTTP-клиент |
| `kostacon-storage` (3) | сохранение/переоткрытие блоков, outputs, key images, meta; reorg-переключение канонической цепи без смешивания ветвей; атомарный откат при неконтигуальной цепи |
| `kostacon-wallet` (3) | детерминизм адресов и roundtrip файла; сканирование/баланс/сборка приватной tx; отказ double-spend и подделанной tx |

---

## 12. Этапы реализации

**Этап 1 (v0.1.0, реализовано).** Криптопримитивы и их тесты; типы/консенсус/валидация/mempool;
SQLite-хранилище; кошелёк; P2P (seed-only, синхронизация по высоте и по хешу, fork choice);
PoW-майнинг; JSON-RPC; genesis; сквозной интеграционный тест; этот README.

**Этап 2 (следующий, без слома формата).**
- Bulletproofs за `RangeProofScheme` (доказательство ~700 байт вместо ~10 КБ на выход; сейчас
  64-битная битовая декомпозиция даёт ~10 КБ бинарно / десятки КБ в JSON).
- CLSAG-агрегация для нескольких входов за интерфейсом входной подписи; увеличение размера
  кольца (например, 16) и политика выбора decoy (gamma-распределение по возрастам).
- Шифрование `wallet.json` паролем; шифрование канала P2P (Noise-подобный handshake).
- Комиссии майнеру: сейчас сжигаются; для выплаты потребуется кошельковый coinbase-выход с
  обязательством на сумму subsidy + Σ fee и доказательство без раскрытия комиссий.
- Хранение mempool на диск, ограничение размера mempool, вытеснение по комиссии (нужна
  безопасная оценка комиссии без раскрытия; в v0.1.0 порядок — FIFO).

**Этап 3.**
- Dandelion++ (stem/fluff) и/или Tor/I2P транспорт; peer discovery (DNS seeds / addr gossip).
- PoUW вместо чистого SHA-256 PoW; подключаемый `ConsensusEngine` уже это допускает.
- Индексация истории, переработка `getblock` для больших цепей, пагинация `scanoutputs`.
- SPV/light-клиенты (compact block filters / nullifier-подобные proofs), мобильный кошелёк.
- Аудит протокола и формальная проверка модели угроз.

---

## 13. Ограничения и честные оговорки

* **Не для продакшена.** Код не аудирован; genesis-ключ основателя — публичный тестовый seed.
* **Фиксированное кольцо 4.** Анонимность отправителя ограничена размером кольца и качеством
  decoys (равномерный выбор среди разблокированных выходов; на ранней цепи decoys мало).
  bLSAG-RCT — упрощённая самостоятельная конструкция (не CLSAG); её стойкость заявлена в
  модели случайного оракула при DLP в Ristretto и неизвестных ключах decoys, но независимого
  аудита не проходила.
* **Range proof — битовая декомпозиция.** Доказательство не компактно: 64 битовых
  обязательства + 64 OR-доказательства (≈ 10 КБ бинарно, ≈ 40 КБ в JSON на выход), поэтому
  блоки и P2P-кадры крупные (блок с coinbase + обычной tx ≈ 100–200 КБ JSON). Интерфейс
  `RangeProofScheme` позволяет заменить схему на Bulletproofs без изменения консенсусной логики,
  но это потребует нового формата доказательства/версии.
* **Комиссия сжигается.** `C_fee` скрыт, но не выплачивается майнеру: coinbase = только subsidy.
  Это упрощает приватность (не нужно доказывать сумму комиссий в coinbase), но уменьшает
  предложение и не даёт рыночного механизма приоритета; в v0.1.0 порядок включения в блок —
  порядок поступления в mempool.
* **Кошелёк в plaintext.** `wallet.json` содержит seed без шифрования; вывод из кошелька
  (view/spend-ключи) через RPC не отдаётся, но файл на диске защищён только ОС.
* **Mempool не персистентен** и не имеет лимита/вытеснения; после рестарта узла неподтверждённые
  транзакции пропадают (их можно переотправить).
* **P2P только seed-пиры**, без discovery, без Dandelion++, без шифрования канала; сообщения
  не аутентифицированы на уровне транспорта (защита — только PoW/подписи/ECDH). Отдельного
  `Ping` нет; обнаружение разрыва — по TCP close или ошибке записи.
* **Монеты и цены.** Экономика фиксирована параметрами; 10 млн KST — верхняя граница до
  вычета сожжённых комиссий. 8 знаков после запятой; переполнения проверяются.
* **Genesis.** `genesis.json` встроен в бинарь; любое изменение параметров genesis меняет
  chain_id. Разные genesis-файлы несовместимы (handshake отвергает соединение).
* **Windows/PowerShell.** Вывод демона может содержать не-ASCII символы в предупреждениях;
  для hex-кодирования JSON в PowerShell 5.1 нет `Convert.ToHexString` — используйте Rust-хелпер
  `call_http` или `sendtransaction`/`sendtoaddress`.
* **SPV/лёгкие клиенты, GUI, PoUW, ZK-SNARK/STARK** не реализованы (см. этапы 2–3).

---

## 14. Лицензия

MIT (см. `Cargo.toml`, `workspace.package.license`).
