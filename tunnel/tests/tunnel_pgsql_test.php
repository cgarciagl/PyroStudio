<?php
/**
 * Pruebas del túnel PHP para PostgreSQL.
 *
 * Levanta `php -S` contra pyro_tunnel_pgsql.php y verifica el protocolo con
 * un servidor real. Requiere la extensión pgsql y PYRO_TEST_PG_URL
 * (postgres://usuario:clave@host:puerto/bd); sin ella las pruebas se omiten.
 * Uso: PYRO_TEST_PG_URL=postgres://postgres:pyro@localhost/postgres php tunnel/tests/tunnel_pgsql_test.php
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
    return [$proc, "http://127.0.0.1:$port/pyro_tunnel_pgsql.php"];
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

function post(string $url, array $fields): string
{
    $ctx = stream_context_create(['http' => [
        'method' => 'POST',
        'header' => "Content-Type: application/x-www-form-urlencoded\r\nAuthorization: Bearer " . GOOD_TOKEN,
        'content' => http_build_query($fields),
        'ignore_errors' => true,
        'timeout' => 10,
    ]]);
    return (string) @file_get_contents($url, false, $ctx);
}

/** Minimal reader for the PyroTunnel v1 binary protocol. */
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

/**
 * Parses a query batch: [headerErrno, results]. Each result has errno,
 * affected, types, rows and message.
 */
function parse_batch(string $body): array
{
    $reader = new Reader($body);
    $reader->u32();
    $reader->u16();
    $headerErrno = $reader->u32();
    $results = [];
    while ($headerErrno === 0 && !$reader->done()) {
        $result = ['errno' => $reader->u32(), 'affected' => $reader->u64()];
        $reader->u64();
        $fields = $reader->u32();
        $rows = $reader->u32();
        $result['types'] = [];
        $result['rows'] = [];
        if ($result['errno'] > 0 || $fields === 0) {
            $result['message'] = $reader->block();
        } else {
            for ($f = 0; $f < $fields; $f++) {
                $reader->block();
                $reader->block();
                $result['types'][] = $reader->u16();
                $reader->u16();
                $reader->u32();
            }
            for ($r = 0; $r < $rows; $r++) {
                $row = [];
                for ($f = 0; $f < $fields; $f++) {
                    $row[] = $reader->block();
                }
                $result['rows'][] = $row;
            }
        }
        $results[] = $result;
        if ($reader->done() || $reader->byte() === 0x00) {
            break;
        }
    }
    return [$headerErrno, $results];
}

function connection_fields(array $pg): array
{
    return [
        'host' => $pg['host'],
        'port' => (string) $pg['port'],
        'login' => $pg['user'],
        'password' => $pg['pass'],
        'db' => $pg['db'],
    ];
}

function query(string $url, array $pg, array $queries, array $extra = []): array
{
    $fields = array_merge(connection_fields($pg), ['actn' => 'Q', 'encodeBase64' => '1'], $extra);
    $fields['q'] = array_map('base64_encode', $queries);
    return parse_batch(post($url, $fields));
}

/** Source of a top-level function of a tunnel script. */
function function_source(string $script, string $name): string
{
    if (!preg_match('/^function ' . preg_quote($name, '/') . '\(.*?^\}$/ms', $script, $m)) {
        return '';
    }
    return $m[0];
}

echo "Túnel PostgreSQL: misma seguridad que pyro_tunnel.php\n";
$mysqlScript = (string) file_get_contents(TUNNEL_DIR . '/pyro_tunnel.php');
$pgScript = (string) file_get_contents(TUNNEL_DIR . '/pyro_tunnel_pgsql.php');
$shared = [
    'pyro_required_token', 'pyro_presented_token', 'pyro_rate_limit_status', 'pyro_rate_limit_fail',
    'pyro_parse_ipv4_loose', 'pyro_canonical_ip', 'pyro_normalize_db_host', 'pyro_parse_cidr',
    'pyro_ip_in_cidr', 'pyro_embedded_ipv4', 'pyro_is_blocked_ip', 'pyro_parse_allowlist',
    'pyro_configured_allowlist', 'pyro_parse_port_allowlist', 'pyro_port_allowed', 'pyro_resolve_host',
    'pyro_parse_db_tls_mode', 'pyro_is_loopback_target', 'pyro_db_tls_plan', 'pyro_configured_db_tls',
];
foreach ($shared as $name) {
    $source = function_source($mysqlScript, $name);
    check($source !== '' && $source === function_source($pgScript, $name), "$name es idéntica");
}
$check = function_source($pgScript, 'pyro_check_db_host');
check($check !== '' && str_replace('// Prefer IPv4: it needs no brackets anywhere', '', $check)
    === str_replace('// Prefer IPv4: mysqli takes it without brackets on every PHP version', '', function_source($mysqlScript, 'pyro_check_db_host')),
    'pyro_check_db_host es idéntica');

$rawUrl = getenv('PYRO_TEST_PG_URL');
if ($rawUrl === false || $rawUrl === '') {
    echo "Túnel PostgreSQL: pruebas con servidor omitidas (defina PYRO_TEST_PG_URL)\n";
    echo "\n$total pruebas, $failures fallos\n";
    exit($failures === 0 ? 0 : 1);
}
if (!extension_loaded('pgsql')) {
    echo "Túnel PostgreSQL: falta la extensión pgsql\n";
    exit(1);
}
$parts = parse_url($rawUrl);
$pg = [
    'host' => $parts['host'] ?? 'localhost',
    'port' => $parts['port'] ?? 5432,
    'user' => urldecode($parts['user'] ?? 'postgres'),
    'pass' => urldecode($parts['pass'] ?? ''),
    'db' => ltrim($parts['path'] ?? '/postgres', '/') ?: 'postgres',
];
$schema = 'pyro_tunnel_' . bin2hex(random_bytes(4));

echo "Túnel PostgreSQL\n";
[$proc, $url] = start_server(['PYRO_TUNNEL_ALLOWED_DB_PORTS' => (string) $pg['port']]);

try {
    $reader = new Reader(post($url, array_merge(connection_fields($pg), ['actn' => 'C'])));
    $reader->u32();
    $reader->u16();
    check($reader->u32() === 0, 'conecta con la base indicada en db');
    $reader->block();
    $reader->block();
    check(str_starts_with((string) $reader->block(), 'PostgreSQL'), 'informa la versión del servidor');

    [$errno, $results] = query($url, $pg, [
        "CREATE SCHEMA $schema",
        "CREATE TABLE $schema.items (id int PRIMARY KEY, name text, ok boolean, data bytea, doc jsonb)",
        "INSERT INTO $schema.items VALUES (1, 'uno', true, '\\x0102', '{\"a\": 1}'), (2, NULL, false, NULL, '{}')",
    ]);
    check($errno === 0 && count($results) === 3 && $results[2]['affected'] === 2, 'ejecuta un lote de DDL e INSERT');

    [, $results] = query($url, $pg, ['SELECT id, name, ok, data, doc ? \'a\' AS has_a FROM items ORDER BY id'], ['schema' => $schema]);
    $select = $results[0] ?? [];
    check(($select['types'] ?? []) === [23, 25, 16, 17, 16], 'informa el OID del tipo de cada columna');
    check(($select['rows'] ?? []) === [['1', 'uno', 't', '\\x0102', 't'], ['2', null, 'f', null, 'f']],
        'devuelve los valores en texto de PostgreSQL y el esquema queda en search_path');

    [, $results] = query($url, $pg, [
        'BEGIN',
        "INSERT INTO $schema.items (id) VALUES (3)",
        "INSERT INTO $schema.items (id) VALUES (1)",
        'COMMIT',
    ]);
    $failed = $results[2] ?? [];
    check(count($results) === 3 && $failed['errno'] > 0 && str_contains((string) $failed['message'], '23505'),
        'se detiene en la sentencia que falla e informa su SQLSTATE');
    [, $results] = query($url, $pg, ["SELECT count(*) FROM $schema.items"]);
    check(($results[0]['rows'][0][0] ?? '') === '2', 'la transacción sin COMMIT se revierte al cerrar');

    [, $results] = query($url, $pg, ["INSERT INTO $schema.items (id) VALUES (9)"], ['readOnly' => '1']);
    check(($results[0]['errno'] ?? 0) > 0, 'readOnly=1 rechaza escrituras en el servidor');

    [, $results] = query($url, $pg, [
        "CREATE FUNCTION $schema.twice(n int) RETURNS int LANGUAGE plpgsql AS $$ DECLARE r int; BEGIN r := n * 2; RETURN r; END $$",
        "SELECT $schema.twice(21)",
    ]);
    check(($results[1]['rows'][0][0] ?? '') === '42', 'acepta cuerpos $$ con := sin tratarlos como parámetros');

    [$errno] = query($url, array_merge($pg, ['pass' => 'clave-incorrecta-' . bin2hex(random_bytes(3))]), ['SELECT 1']);
    $trust = $errno === 0;
    check($trust || $errno === 2002, 'una contraseña incorrecta devuelve el error de conexión');

    [$errno] = query($url, array_merge($pg, ['port' => 3306]), ['SELECT 1']);
    check($errno === 218, 'rechaza puertos fuera de la lista');
} finally {
    query($url, $pg, ["DROP SCHEMA IF EXISTS $schema CASCADE"]);
    stop_server($proc);
}

echo "\n$total pruebas, $failures fallos\n";
exit($failures === 0 ? 0 : 1);
