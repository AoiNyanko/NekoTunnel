//! Process-local console language. Protocol markers and error matching are invariant.
use std::{env, fmt, sync::OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Language {
    English,
    Chinese,
    Japanese,
    Korean,
}

fn parse(tag: &str) -> Language {
    match tag
        .trim()
        .split(['-', '_', '.', '@', ':'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "zh" => Language::Chinese,
        "ja" => Language::Japanese,
        "ko" => Language::Korean,
        _ => Language::English,
    }
}

fn detect() -> Language {
    if let Some(tag) = env::var("NEKO_LOG_LANG")
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        return parse(&tag);
    }
    #[cfg(windows)]
    {
        // LANGID's low 10 bits identify the language, independent of region.
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        match id & 0x03ff {
            0x04 => Language::Chinese,
            0x11 => Language::Japanese,
            0x12 => Language::Korean,
            _ => Language::English,
        }
    }
    #[cfg(not(windows))]
    {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .filter_map(|key| env::var(key).ok())
            .find(|s| !s.trim().is_empty())
            .map_or(Language::English, |s| parse(&s))
    }
}

fn language() -> Language {
    static LANG: OnceLock<Language> = OnceLock::new();
    *LANG.get_or_init(detect)
}

#[cfg(feature = "node")]
pub fn code() -> &'static str {
    match language() {
        Language::English => "en",
        Language::Chinese => "zh",
        Language::Japanese => "ja",
        Language::Korean => "ko",
    }
}

// Every message must have all four translations at compile time.
macro_rules! messages {
    ($($(#[$attr:meta])* $key:ident => [$en:literal, $zh:literal, $ja:literal, $ko:literal],)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Message { $($(#[$attr])* $key,)* }
        impl Message {
            fn translated(self, lang: Language) -> &'static str {
                match self { $($(#[$attr])* Self::$key => [$en, $zh, $ja, $ko][lang as usize],)* }
            }
        }
        #[test]
        fn complete_catalogue() {
            $(for translated in [$zh, $ja, $ko] {
                assert!(!translated.is_empty());
                assert_eq!(translated.matches("{n}").count(), $en.matches("{n}").count());
            })*
        }
    };
}

messages! {
    RequestTimeout => ["The request timed out after 10 seconds.","请求超过 10 秒","リクエストが 10 秒でタイムアウトしました。","요청 시간이 10초를 초과했습니다."],
    ApiUnreachable => ["Could not connect to the API server.","无法连接 API 服务器","API サーバーに接続できませんでした。","API 서버에 연결할 수 없습니다."],
    TlsClosed => ["The server closed the connection during the TLS handshake.","TLS 握手期间对端提前关闭连接","TLS ハンドシェイク中にサーバーが接続を閉じました。","TLS 핸드셰이크 도중 서버가 연결을 종료했습니다."],
    TlsFailed => ["TLS handshake failed. Check the certificate and network connection.","TLS 握手失败，请检查证书和网络","TLS ハンドシェイクに失敗しました。証明書とネットワーク接続を確認してください。","TLS 핸드셰이크에 실패했습니다. 인증서와 네트워크 연결을 확인하세요."],
    NoData => ["The channel closed after 45 seconds without data from the peer.","45 秒未收到对端数据，通道已关闭","相手から 45 秒間データが届かなかったため、チャネルを閉じました。","45초 동안 상대 기기에서 데이터를 받지 못해 채널을 닫았습니다."],
    IdTimeout => ["The ID server did not respond.","ID 服务器未响应","ID サーバーから応答がありません。","ID 서버가 응답하지 않습니다."],
    PrivateRelay => ["Configure a local rule to use this private relay.","内网中继需要在本机设置节点规则","プライベートリレーを使うには、この端末でルールを設定してください。","사설 릴레이를 사용하려면 이 기기에 규칙을 설정하세요."],
    Upgrade => ["WebSocket upgrade failed.","WebSocket 升级失败","WebSocket へのアップグレードに失敗しました。","WebSocket 업그레이드에 실패했습니다."],
    BadFrame => ["Received an invalid encrypted frame.","收到无效的加密帧","無効な暗号化フレームを受信しました。","잘못된 암호화 프레임을 수신했습니다."],
    ServiceDenied => ["The remote service is unavailable or access was denied.","远端服务不可用或未授权","リモートサービスが利用できないか、アクセスが拒否されました。","원격 서비스를 사용할 수 없거나 접근이 거부되었습니다."],
    Denied => ["Authentication failed or access was denied.","认证或授权未通过","認証に失敗したか、アクセスが拒否されました。","인증에 실패했거나 접근이 거부되었습니다."],
    RateLimited => ["Too many sign-in attempts.","登录请求过于频繁","ログイン試行回数が上限を超えました。","로그인 시도 횟수가 너무 많습니다."],
    Cancelled => ["The connection request was canceled.","申请已取消","接続要求がキャンセルされました。","연결 요청이 취소되었습니다."],
    BrokenPipe => ["Connection closed (BrokenPipe).","连接已结束（BrokenPipe）","接続が終了しました（BrokenPipe）。","연결이 종료되었습니다(BrokenPipe)."],
    Closed => ["Connection closed.","连接已结束","接続が終了しました。","연결이 종료되었습니다."],
    Refused => ["The ID server rejected registration.","ID 服务器拒绝注册","ID サーバーが登録を拒否しました。","ID 서버가 등록을 거부했습니다."],
    Timeout => ["The operation timed out.","操作超时","処理がタイムアウトしました。","작업 시간이 초과되었습니다."],
    ConnectionDenied => ["Connection refused.","连接被拒绝","接続が拒否されました。","연결이 거부되었습니다."],
    ConnectTimeout => ["The connection timed out.","连接超时","接続がタイムアウトしました。","연결 시간이 초과되었습니다."],
    Permission => ["Permission denied.","权限不足","権限がありません。","권한이 없습니다."],
    Missing => ["Local service or file not found.","本地服务或文件不存在","ローカルサービスまたはファイルが見つかりません。","로컬 서비스 또는 파일을 찾을 수 없습니다."],
    Io => ["An I/O error occurred.","读写失败","入出力エラーが発生しました。","입출력 오류가 발생했습니다."],
    Failed => ["The operation failed.","操作失败","処理に失敗しました。","작업에 실패했습니다."],
    Login => ["Access control","接入验证","接続認証","접속 인증"],
    Sysinfo => ["Device reporting","API 设备上报","API 端末情報送信","API 기기 정보 전송"],
    Heartbeat => ["API heartbeat","API 心跳","API ハートビート","API 하트비트"],
    Uploaded => ["Device information registered.","设备信息已登记","端末情報を登録しました。","기기 정보를 등록했습니다."],
    UnknownDevice => ["The server does not recognize this device yet. Retrying automatically.","服务器尚未识别设备，将自动重试","サーバーが端末を認識していません。自動的に再試行します。","서버가 기기를 인식하지 못했습니다. 자동으로 다시 시도합니다."],
    History => ["Device history","接入记录","接続履歴","접속 기록"],
    SaveHistory => ["Could not save device history. Check directory permissions and free disk space.","无法保存设备记录，请检查配置目录权限和剩余空间","接続履歴を保存できません。フォルダーの権限と空き容量を確認してください。","접속 기록을 저장할 수 없습니다. 폴더 권한과 여유 공간을 확인하세요."],
    Pending => ["A new device is waiting for the owner's approval.","新设备正在等待机主审批","新しい端末が所有者の承認を待っています。","새 기기가 소유자의 승인을 기다리고 있습니다."],
    Sharing => ["Sharing","共享","共有","공유"],
    ConfigChanged => ["Configuration changed. Closing active connections.","配置已变更，正在关闭现有连接","設定が変更されたため、接続を終了します。","설정이 변경되어 기존 연결을 종료합니다."],
    Host => ["Host session","被控会话","ホストセッション","호스트 세션"],
    TaskFailed => ["The session task ended unexpectedly.","会话任务异常结束","セッションの処理が予期せず終了しました。","세션 작업이 예기치 않게 종료되었습니다."],
    #[cfg(unix)] Ipc => ["Local IPC","本机通信","ローカル通信","로컬 통신"],
    Forward => ["Local forwarding","本机转发","ローカル転送","로컬 전달"],
    Encrypted => ["Encrypted channel","加密通道","暗号化チャネル","암호화 채널"],
    Controller => ["Controller session","主控会话","コントローラーセッション","제어 세션"],
    Established => ["Authentication succeeded. Encrypted session established.","验证已通过，已建立加密会话","認証に成功し、暗号化セッションを確立しました。","인증에 성공하여 암호화 세션을 시작했습니다."],
    Disconnected => ["The owner disconnected this session.","机主已断开此连接","所有者がこの接続を切断しました。","소유자가 이 연결을 종료했습니다."],
    Service => ["Service forwarding","服务转发","サービス転送","서비스 전달"],
    Registration => ["HBBS registration","HBBS 注册","HBBS 登録","HBBS 등록"],
    ViaWss => ["Registered over WSS.","已通过 WSS 注册","WSS で登録しました。","WSS로 등록했습니다."],
    ViaUdp => ["Registered over UDP.","已通过 UDP 注册","UDP で登録しました。","UDP로 등록했습니다."],
    RelayRequest => ["Relay request","中继请求","リレー要求","릴레이 요청"],
    Wss => ["WSS relay negotiation","WSS 中继协商","WSS リレーの接続交渉","WSS 릴레이 연결 협상"],
    Relay => ["Relay negotiation","中继协商","リレーの接続交渉","릴레이 연결 협상"],
    Rtc => ["WebRTC negotiation","WebRTC 协商","WebRTC の接続交渉","WebRTC 연결 협상"],
    Lan => ["LAN negotiation","局域网协商","LAN 接続の交渉","LAN 연결 협상"],
    Punch => ["Hole punching","打洞协商","ホールパンチング","홀 펀칭"],
    IncomingTimeout => ["Request timed out after {n} seconds. Still listening for connections.","接入超时（{n} 秒），仍在等待其他连接","接続要求が {n} 秒でタイムアウトしました。引き続き接続を待ち受けます。","연결 요청 시간이 {n}초를 초과했습니다. 다른 연결을 계속 기다립니다."],
    #[cfg(unix)] Cleanup => ["Could not remove the local socket.","清理套接字失败","ソケットを削除できませんでした。","소켓을 삭제할 수 없습니다."],
    Retry => ["Retrying automatically.","将自动重试","自動的に再試行します。","자동으로 다시 시도합니다."],
    StatusDelayed => ["Online status may be out of date. Retrying automatically.","在线状态可能延迟，将自动重试","オンライン状態の反映が遅れる場合があります。自動的に再試行します。","온라인 상태 반영이 지연될 수 있습니다. 자동으로 다시 시도합니다."],
    ShareRetry => ["Sharing is temporarily unavailable. Retrying in 2 seconds.","共享暂时不可用，2 秒后重试","共有を一時的に利用できません。2 秒後に再試行します。","일시적으로 공유할 수 없습니다. 2초 후 다시 시도합니다."],
    Muted => ["Repeated warnings suppressed: {n}.","此前合并 {n} 次同类提示","同じ警告を {n} 件省略しました。","중복 경고 {n}건을 생략했습니다."],
    Count => ["Consecutive failures: {n}.","连续失败 {n} 次","連続失敗回数は {n} 回です。","연속 실패 횟수는 {n}회입니다."],
    Recovered => ["Service restored after {n} consecutive failures.","已恢复（此前连续失败 {n} 次）","{n} 回連続で失敗した後、復旧しました。","{n}회 연속 실패 후 복구되었습니다."],
    RecoveredOnce => ["Service restored after one failed attempt.","已恢复（此前失败 1 次）","1 回の失敗後に復旧しました。","1회 실패 후 복구되었습니다."],
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.translated(language()))
    }
}

impl Message {
    pub fn count(self, n: u64) -> String {
        self.translated(language()).replace("{n}", &n.to_string())
    }
}

#[test]
fn accepts_region_and_encoding_suffixes() {
    assert_eq!(parse("ZH-Hant-TW"), Language::Chinese);
    assert_eq!(parse("ja_JP.UTF-8"), Language::Japanese);
    assert_eq!(parse("ko-KR"), Language::Korean);
    for raw in ["", "en-GB", "C", "POSIX", "de_DE.UTF-8", "zhx"] {
        assert_eq!(parse(raw), Language::English);
    }
}
