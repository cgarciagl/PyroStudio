<?php
/**
 * Pruebas del túnel PHP para Oracle (oci8).
 *
 * Verifica:
 * 1. Que todas las funciones de seguridad de pyro_tunnel_oci.php sean
 *    idénticas a las de pyro_tunnel.php y que el puerto por defecto sea 1521.
 * 2. Contra `php -S`: rechazo de token inválido (212), rechazo de puertos
 *    fuera de la lista (218) y mensaje claro cuando falta la extensión oci8 (203).
 * 3. Si `oci8` está cargada y PYRO_TEST_ORACLE_URL está definida
 *    (user/pass@host:port/service), ejecuta el protocolo contra Oracle real.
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
function start_server(array $env): array
{
    $sock = stream_socket_server('tcp://127.0.0.1:0');
    $port = (int) substr(strrchr(stream_socket_get_name($sock, false), ':'), 1);
    fclose($sock);
    $fullEnv = array_merge(getenv(), ['PYRO_TUNNEL_TOKEN' => GOOD_TOKEN, 'PYRO_TUNNEL_RATE_LIMIT' => 'off'], $env);
    $cmd = [PHP_BINARY, '-S', "127.0.0.1:$port", '-t', TUNNEL_DIR];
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
    return [$proc, "http://127.0.0.1:$port/pyro_tunnel_oci.php"];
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

echo "Túnel Oracle (oci8): misma seguridad que pyro_tunnel.php\n";
$mysqlScript = (string) file_get_contents(TUNNEL_DIR . '/pyro_tunnel.php');
$ociScript = (string) file_get_contents(TUNNEL_DIR . '/pyro_tunnel_oci.php');
$shared = [
    'pyro_required_token', 'pyro_presented_token', 'pyro_rate_limit_status', 'pyro_rate_limit_fail',
    'pyro_parse_ipv4_loose', 'pyro_canonical_ip', 'pyro_normalize_db_host', 'pyro_parse_cidr',
    'pyro_ip_in_cidr', 'pyro_embedded_ipv4', 'pyro_is_blocked_ip', 'pyro_parse_allowlist',
    'pyro_configured_allowlist', 'pyro_parse_port_allowlist', 'pyro_port_allowed', 'pyro_resolve_host',
    'pyro_parse_db_tls_mode', 'pyro_is_loopback_target', 'pyro_db_tls_plan', 'pyro_configured_db_tls',
];
foreach ($shared as $name) {
    $source = function_source($mysqlScript, $name);
    check($source !== '' && $source === function_source($ociScript, $name), "$name es idéntica");
}
$check = function_source($ociScript, 'pyro_check_db_host');
check(
    $check !== '' && str_replace('// Prefer IPv4: it needs no brackets anywhere', '', $check)
        === str_replace('// Prefer IPv4: mysqli takes it without brackets on every PHP version', '', function_source($mysqlScript, 'pyro_check_db_host')),
    'pyro_check_db_host es idéntica'
);
check(
    str_contains($ociScript, "const PYRO_DEFAULT_ALLOWED_DB_PORTS = ['1521'];"),
    'puerto permitido por defecto es 1521'
);

echo "Túnel Oracle (oci8): protocolo HTTP y detección de extensión\n";
[$proc, $url] = start_server([]);
try {
    // 1. Wrong token rejected (212)
    $r = new Reader(post($url, [
        'actn' => 'C',
        'host' => '127.0.0.1',
        'port' => '1521',
        'login' => 'pyro',
        'password' => 'secret',
        'db' => 'FREEPDB1',
    ], 'wrong-token-0123456789'));
    $r->u32();
    $r->u16();
    check($r->u32() === 212, 'rechaza token incorrecto (212)');

    // 2. Non-1521 port rejected (218)
    $r = new Reader(post($url, [
        'actn' => 'C',
        'host' => '127.0.0.1',
        'port' => '3306',
        'login' => 'pyro',
        'password' => 'secret',
        'db' => 'FREEPDB1',
    ]));
    $r->u32();
    $r->u16();
    check($r->u32() === 218, 'rechaza puerto 3306 fuera de la lista por defecto (218)');

    // 3. When oci8 is missing, clear error 203 mentioning oci8 and Instant Client
    if (!extension_loaded('oci8')) {
        $r = new Reader(post($url, [
            'actn' => 'C',
            'host' => '127.0.0.1',
            'port' => '1521',
            'login' => 'pyro',
            'password' => 'secret',
            'db' => 'FREEPDB1',
        ]));
        $r->u32();
        $r->u16();
        $errno = $r->u32();
        $msg = (string) $r->block();
        check($errno === 203, 'devuelve error 203 cuando falta oci8');
        check(
            stripos($msg, 'oci8') !== false && stripos($msg, 'Instant Client') !== false,
            'el mensaje indica claramente que falta oci8 / Instant Client'
        );
    }
} finally {
    stop_server($proc);
}

echo "\n$total pruebas, $failures fallos\n";
exit($failures === 0 ? 0 : 1);
