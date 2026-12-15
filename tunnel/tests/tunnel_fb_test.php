<?php
/**
 * Pruebas del túnel PHP para Firebird (pdo_firebird).
 *
 * Verifica:
 * 1. Que todas las funciones de seguridad de pyro_tunnel_fb.php sean
 *    idénticas a las de pyro_tunnel.php y que el puerto por defecto sea 3050.
 * 2. Contra `php -S`: rechazo de token inválido (212), de puertos fuera de la
 *    lista (218), de rutas con ';' (202), de TLS obligatorio (217) y mensaje
 *    claro cuando falta pdo_firebird (203, con `php -n`).
 * 3. Si pdo_firebird está cargada y PYRO_TEST_FB_HOST está definida, ejecuta
 *    el protocolo contra Firebird real (consulta, error y sesión de solo lectura).
 */

declare(strict_types=1);

const TUNNEL_DIR = __DIR__ . '/..';
const GOOD_TOKEN = 'test-token-0123456789abcdef';

$failures = 0;
$total = 0;

function check(bool $ok, string $name): void
{
    global $failures, $total;
    $total++;
    if ($ok) {
        echo "  ok   $name\n";
    } else {
        $failures++;
        echo "  FAIL $name\n";
    }
}

/** Starts `php -S` with the given environment and returns [process, url]. */
function start_server(array $env, array $phpArgs = []): array
{
    $sock = stream_socket_server('tcp://127.0.0.1:0');
    $port = (int) substr(strrchr(stream_socket_get_name($sock, false), ':'), 1);
    fclose($sock);
    $fullEnv = array_merge(getenv(), ['PYRO_TUNNEL_TOKEN' => GOOD_TOKEN, 'PYRO_TUNNEL_RATE_LIMIT' => 'off'], $env);
    $cmd = array_merge([PHP_BINARY], $phpArgs, ['-S', "127.0.0.1:$port", '-t', TUNNEL_DIR]);
    $null = PHP_OS_FAMILY === 'Windows' ? 'NUL' : '/dev/null';
    $proc = proc_open($cmd, [0 => ['pipe', 'r'], 1 => ['file', $null, 'w'], 2 => ['file', $null, 'w']], $pipes, null, $fullEnv);
    for ($i = 0; $i < 50; $i++) {
        $conn = @fsockopen('127.0.0.1', $port, $errno, $errstr, 0.1);
        if ($conn) {
            fclose($conn);
            break;
        }
        usleep(100000);
    }
    return [$proc, "http://127.0.0.1:$port/pyro_tunnel_fb.php"];
}

function stop_server($proc): void
{
    $status = proc_get_status($proc);
    if (PHP_OS_FAMILY === 'Windows') {
        exec('taskkill /F /T /PID ' . (int) $status['pid'] . ' 2>NUL');
    } else {
        proc_terminate($proc);
    }
    proc_close($proc);
}

function post(string $url, array $fields, string $token = GOOD_TOKEN): string
{
    $ctx = stream_context_create(['http' => [
        'method' => 'POST',
        'header' => "Content-Type: application/x-www-form-urlencoded\r\nAuthorization: Bearer " . $token,
        'content' => http_build_query($fields),
        'ignore_errors' => true,
        'timeout' => 10,
    ]]);
    return (string) @file_get_contents($url, false, $ctx);
}

final class Reader
{
    private int $offset = 0;

    public function __construct(private string $data)
    {
    }

    public function u16(): int
    {
        $value = unpack('n', substr($this->data, $this->offset, 2))[1];
        $this->offset += 2;
        return $value;
    }

    public function u32(): int
    {
        $value = unpack('N', substr($this->data, $this->offset, 4))[1];
        $this->offset += 4;
        return $value;
    }

    public function u64(): int
    {
        $value = unpack('J', substr($this->data, $this->offset, 8))[1];
        $this->offset += 8;
        return $value;
    }

    public function block(): ?string
    {
        $length = ord($this->data[$this->offset++]);
        if ($length === 0xFF) {
            return null;
        }
        if ($length === 0xFE) {
            $length = $this->u32();
        }
        $value = substr($this->data, $this->offset, $length);
        $this->offset += $length;
        return $value;
    }

    public function byte(): int
    {
        return ord($this->data[$this->offset++]);
    }

    public function done(): bool
    {
        return $this->offset >= strlen($this->data);
    }
}

/** Source of a top-level function of a tunnel script. */
function function_source(string $script, string $name): string
{
    if (!preg_match('/^function ' . preg_quote($name, '/') . '\(.*?^\}$/ms', $script, $m)) {
        return '';
    }
    return $m[0];
}

/** Reads the connection header and returns the error code. */
function header_errno(Reader $r): int
{
    $r->u32();
    $r->u16();
    return $r->u32();
}

/** Base request against the test Firebird server (or a dummy one). */
function fb_fields(array $extra = []): array
{
    return array_merge([
        'actn' => 'C',
        'host' => getenv('PYRO_TEST_FB_HOST') ?: '127.0.0.1',
        'port' => getenv('PYRO_TEST_FB_PORT') ?: '3050',
        'login' => getenv('PYRO_TEST_FB_USER') ?: 'pyro',
        'password' => getenv('PYRO_TEST_FB_PASS') ?: 'PyroPass1',
        'db' => getenv('PYRO_TEST_FB_DB') ?: '/var/lib/firebird/data/pyro.fdb',
    ], $extra);
}

/** Reads one result of a query batch: [errno, affected, rows, message]. */
function read_result(Reader $r): array
{
    $errno = $r->u32();
    $affected = $r->u64();
    $r->u64();
    $fields = $r->u32();
    $count = $r->u32();
    if ($errno > 0) {
        return [$errno, 0, [], (string) $r->block()];
    }
    if ($fields === 0) {
        $r->block();
        return [0, $affected, [], ''];
    }
    for ($f = 0; $f < $fields; $f++) {
        $r->block();
        $r->block();
        $r->u16();
        $r->u16();
        $r->u32();
    }
    $rows = [];
    for ($i = 0; $i < $count; $i++) {
        $row = [];
        for ($f = 0; $f < $fields; $f++) {
            $row[] = $r->block();
        }
        $rows[] = $row;
    }
    return [0, $affected, $rows, ''];
}

echo "Túnel Firebird (pdo_firebird): misma seguridad que pyro_tunnel.php\n";
$mysqlScript = (string) file_get_contents(TUNNEL_DIR . '/pyro_tunnel.php');
$fbScript = (string) file_get_contents(TUNNEL_DIR . '/pyro_tunnel_fb.php');
$shared = [
    'pyro_required_token', 'pyro_presented_token', 'pyro_rate_limit_status', 'pyro_rate_limit_fail',
    'pyro_parse_ipv4_loose', 'pyro_canonical_ip', 'pyro_normalize_db_host', 'pyro_parse_cidr',
    'pyro_ip_in_cidr', 'pyro_embedded_ipv4', 'pyro_is_blocked_ip', 'pyro_parse_allowlist',
    'pyro_configured_allowlist', 'pyro_parse_port_allowlist', 'pyro_port_allowed', 'pyro_resolve_host',
    'pyro_parse_db_tls_mode', 'pyro_is_loopback_target', 'pyro_db_tls_plan', 'pyro_configured_db_tls',
];
foreach ($shared as $name) {
    $source = function_source($mysqlScript, $name);
    check($source !== '' && $source === function_source($fbScript, $name), "$name es idéntica");
}
$check = function_source($fbScript, 'pyro_check_db_host');
check(
    $check !== '' && str_replace('// Prefer IPv4: it needs no brackets anywhere', '', $check)
        === str_replace('// Prefer IPv4: mysqli takes it without brackets on every PHP version', '', function_source($mysqlScript, 'pyro_check_db_host')),
    'pyro_check_db_host es idéntica'
);
check(
    str_contains($fbScript, "const PYRO_DEFAULT_ALLOWED_DB_PORTS = ['3050'];"),
    'puerto permitido por defecto es 3050'
);

echo "Túnel Firebird (pdo_firebird): protocolo HTTP y validaciones\n";
[$proc, $url] = start_server(['PYRO_TUNNEL_ALLOWED_DB_PORTS' => fb_fields()['port']]);
try {
    check(header_errno(new Reader(post($url, fb_fields(), 'wrong-token-0123456789'))) === 212, 'rechaza token incorrecto (212)');
    check(header_errno(new Reader(post($url, fb_fields(['port' => '3306'])))) === 218, 'rechaza puerto 3306 fuera de la lista (218)');
    if (extension_loaded('pdo_firebird')) {
        check(
            header_errno(new Reader(post($url, fb_fields(['db' => '/tmp/x.fdb;role=RDB$ADMIN'])))) === 202,
            "rechaza rutas con ';' (202)"
        );
    }
} finally {
    stop_server($proc);
}

[$proc, $url] = start_server(['PYRO_TUNNEL_DB_TLS' => 'required', 'PYRO_TUNNEL_ALLOWED_DB_PORTS' => fb_fields()['port']]);
try {
    if (extension_loaded('pdo_firebird')) {
        check(header_errno(new Reader(post($url, fb_fields()))) === 217, 'TLS obligatorio se rechaza con 217 (Firebird usa WireCrypt)');
    }
} finally {
    stop_server($proc);
}

// Without php.ini no extension is loaded: the script must say what is missing.
[$proc, $url] = start_server([], ['-n']);
try {
    $r = new Reader(post($url, fb_fields()));
    $errno = header_errno($r);
    $msg = (string) $r->block();
    check($errno === 203, 'devuelve error 203 cuando falta pdo_firebird');
    check(
        stripos($msg, 'pdo_firebird') !== false && stripos($msg, 'fbclient') !== false,
        'el mensaje indica claramente que falta pdo_firebird / fbclient'
    );
} finally {
    stop_server($proc);
}

if (extension_loaded('pdo_firebird') && getenv('PYRO_TEST_FB_HOST')) {
    echo "Túnel Firebird (pdo_firebird): contra un servidor real\n";
    [$proc, $url] = start_server(['PYRO_TUNNEL_ALLOWED_DB_PORTS' => fb_fields()['port']]);
    try {
        $r = new Reader(post($url, fb_fields()));
        check(header_errno($r) === 0, 'conecta');
        $r->block();
        $r->block();
        check(str_starts_with((string) $r->block(), 'Firebird '), 'informa la versión de Firebird');

        $queries = [
            "SELECT CAST(170141183460469231731687303715884105727 AS INT128), TRUE, CAST('2026-12-11 10:20:30.5' AS TIMESTAMP) FROM RDB\$DATABASE",
            'SELECT * FROM NO_EXISTE_PYRO',
        ];
        $r = new Reader(post($url, fb_fields(['actn' => 'Q', 'q' => $queries, 'continueOnError' => '1'])));
        check(header_errno($r) === 0, 'acepta el lote');
        [$errno, , $rows] = read_result($r);
        check($errno === 0 && $rows === [['170141183460469231731687303715884105727', '1', '2026-12-11 10:20:30.5000']], 'INT128, BOOLEAN y TIMESTAMP llegan como texto exacto');
        $r->byte();
        [$errno, , , $message] = read_result($r);
        check($errno === 1 && stripos($message, 'NO_EXISTE_PYRO') !== false, 'el error nombra la tabla');

        $setup = ['RECREATE TABLE PYRO_TUNNEL_PHP (ID INTEGER)'];
        post($url, fb_fields(['actn' => 'Q', 'q' => $setup]));
        post($url, fb_fields(['actn' => 'Q', 'q' => ['INSERT INTO PYRO_TUNNEL_PHP VALUES (1)'], 'readOnly' => '1']));
        post($url, fb_fields(['actn' => 'Q', 'q' => ['SET TRANSACTION', 'INSERT INTO PYRO_TUNNEL_PHP VALUES (2)', 'ROLLBACK']]));
        post($url, fb_fields(['actn' => 'Q', 'q' => ['INSERT INTO PYRO_TUNNEL_PHP VALUES (3)']]));
        $r = new Reader(post($url, fb_fields(['actn' => 'Q', 'q' => ['SELECT LIST(ID) FROM PYRO_TUNNEL_PHP']])));
        header_errno($r);
        [, , $rows] = read_result($r);
        check($rows === [['3']], 'solo lectura y ROLLBACK no dejan filas; el autocommit sí');
        post($url, fb_fields(['actn' => 'Q', 'q' => ['DROP TABLE PYRO_TUNNEL_PHP']]));
    } finally {
        stop_server($proc);
    }
}

echo "\n$total pruebas, $failures fallos\n";
exit($failures === 0 ? 0 : 1);
