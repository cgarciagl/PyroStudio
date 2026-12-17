<?php
/**
 * Pruebas del túnel PHP para SQL Server (pdo_sqlsrv).
 *
 * Verifica:
 * 1. Que todas las funciones de seguridad de pyro_tunnel_mssql.php sean
 *    idénticas a las de pyro_tunnel.php y que el puerto por defecto sea 1433.
 * 2. Contra `php -S`: rechazo de token inválido (212), de puertos fuera de la
 *    lista (218), de nombres de base con saltos de línea (202) y mensaje claro
 *    cuando falta pdo_sqlsrv (203, con `php -n`).
 * 3. Funciones puras: DSN con llaves, texto de error y detección de COMMIT.
 * 4. Si pdo_sqlsrv está cargada y PYRO_TEST_MSSQL_HOST está definida, ejecuta
 *    el protocolo contra SQL Server real (tipos, Unicode, errores, varios
 *    conjuntos de resultados, transacciones y sesión de solo lectura).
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
    return [$proc, "http://127.0.0.1:$port/pyro_tunnel_mssql.php"];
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

/** Base request against the test SQL Server (or a dummy one). */
function ms_fields(array $extra = []): array
{
    return array_merge([
        'actn' => 'C',
        'host' => getenv('PYRO_TEST_MSSQL_HOST') ?: '127.0.0.1',
        'port' => getenv('PYRO_TEST_MSSQL_PORT') ?: '1433',
        'login' => getenv('PYRO_TEST_MSSQL_USER') ?: 'sa',
        'password' => getenv('PYRO_TEST_MSSQL_PASS') ?: 'PyroPass123!',
        'db' => getenv('PYRO_TEST_MSSQL_DB') ?: 'master',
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

/** Reads every result of a batch: list of [errno, affected, rows, message]. */
function read_all(string $response): array
{
    $r = new Reader($response);
    $out = [header_errno($r)];
    while (!$r->done()) {
        $out[] = read_result($r);
        if ($r->done() || $r->byte() === 0) {
            break;
        }
    }
    return $out;
}

echo "Túnel SQL Server (pdo_sqlsrv): misma seguridad que pyro_tunnel.php\n";
$mysqlScript = (string) file_get_contents(TUNNEL_DIR . '/pyro_tunnel.php');
$msScript = (string) file_get_contents(TUNNEL_DIR . '/pyro_tunnel_mssql.php');
$shared = [
    'pyro_required_token', 'pyro_presented_token', 'pyro_rate_limit_status', 'pyro_rate_limit_fail',
    'pyro_parse_ipv4_loose', 'pyro_canonical_ip', 'pyro_normalize_db_host', 'pyro_parse_cidr',
    'pyro_ip_in_cidr', 'pyro_embedded_ipv4', 'pyro_is_blocked_ip', 'pyro_parse_allowlist',
    'pyro_configured_allowlist', 'pyro_parse_port_allowlist', 'pyro_port_allowed', 'pyro_resolve_host',
    'pyro_parse_db_tls_mode', 'pyro_is_loopback_target', 'pyro_db_tls_plan', 'pyro_configured_db_tls',
];
foreach ($shared as $name) {
    $source = function_source($mysqlScript, $name);
    check($source !== '' && $source === function_source($msScript, $name), "$name es idéntica");
}
$check = function_source($msScript, 'pyro_check_db_host');
check(
    $check !== '' && str_replace('// Prefer IPv4: it needs no brackets anywhere', '', $check)
        === str_replace('// Prefer IPv4: mysqli takes it without brackets on every PHP version', '', function_source($mysqlScript, 'pyro_check_db_host')),
    'pyro_check_db_host es idéntica'
);
check(
    str_contains($msScript, "const PYRO_DEFAULT_ALLOWED_DB_PORTS = ['1433'];"),
    'puerto permitido por defecto es 1433'
);
check(stripos($msScript, 'firebird') === false && !str_contains($msScript, 'pyro_fb_'), 'no quedan restos del túnel de Firebird');

echo "Túnel SQL Server (pdo_sqlsrv): funciones puras\n";
define('PYRO_TUNNEL_LIB', true);
require TUNNEL_DIR . '/pyro_tunnel_mssql.php';
check(
    pyro_mssql_dsn('10.0.0.5', 1433, 'ventas', null)
        === 'sqlsrv:Server=tcp:10.0.0.5,1433;LoginTimeout=15;MultipleActiveResultSets=false;Database=ventas;Encrypt=no;TrustServerCertificate=yes',
    'DSN sin TLS'
);
check(
    pyro_mssql_dsn('10.0.0.5', 1433, 'mi;base}x', ['verify' => true, 'hostname' => 'db.example.com'])
        === 'sqlsrv:Server=tcp:10.0.0.5,1433;LoginTimeout=15;MultipleActiveResultSets=false;Database={mi;base}}x};Encrypt=yes;TrustServerCertificate=no;HostNameInCertificate=db.example.com',
    "DSN con TLS verificado y nombre de base con ';' y '}' entre llaves"
);
check(
    str_ends_with(pyro_mssql_dsn('127.0.0.1', 1433, '', ['verify' => false, 'hostname' => '']), ';Encrypt=yes;TrustServerCertificate=yes')
        && !str_contains(pyro_mssql_dsn('127.0.0.1', 1433, '', null), 'Database='),
    'DSN con TLS sin verificar y sin base'
);
check(!pyro_mssql_valid_database("ventas\r\nx") && pyro_mssql_valid_database('') && pyro_mssql_valid_database('Mi Base'), 'valida el nombre de la base');
$pdoError = new PDOException('x');
$pdoError->errorInfo = ['42S02', 208, "[Microsoft][ODBC Driver 18 for SQL Server][SQL Server]Invalid object name 'nada'."];
check(pyro_mssql_error_text($pdoError) === "Msg 208: Invalid object name 'nada'.", 'el error conserva el número y quita los prefijos ODBC');
check(pyro_mssql_commits('UPDATE t SET a = 1; COMMIT'), 'detecta COMMIT al final de un lote');
check(!pyro_mssql_commits("SELECT 'COMMIT' AS [commit] -- commit\n/* COMMIT */"), 'ignora COMMIT en cadenas, nombres y comentarios');

echo "Túnel SQL Server (pdo_sqlsrv): protocolo HTTP y validaciones\n";
[$proc, $url] = start_server(['PYRO_TUNNEL_ALLOWED_DB_PORTS' => ms_fields()['port']]);
try {
    check(header_errno(new Reader(post($url, ms_fields(), 'wrong-token-0123456789'))) === 212, 'rechaza token incorrecto (212)');
    check(header_errno(new Reader(post($url, ms_fields(['port' => '3306'])))) === 218, 'rechaza puerto 3306 fuera de la lista (218)');
    if (extension_loaded('pdo_sqlsrv')) {
        check(header_errno(new Reader(post($url, ms_fields(['db' => "master\nx"])))) === 202, 'rechaza nombres de base con saltos de línea (202)');
    }
} finally {
    stop_server($proc);
}

// Without php.ini no extension is loaded: the script must say what is missing.
[$proc, $url] = start_server([], ['-n']);
try {
    $r = new Reader(post($url, ms_fields()));
    $errno = header_errno($r);
    $msg = (string) $r->block();
    check($errno === 203, 'devuelve error 203 cuando falta pdo_sqlsrv');
    check(
        stripos($msg, 'pdo_sqlsrv') !== false && stripos($msg, 'ODBC') !== false,
        'el mensaje indica claramente que falta pdo_sqlsrv / el driver ODBC'
    );
} finally {
    stop_server($proc);
}

if (extension_loaded('pdo_sqlsrv') && getenv('PYRO_TEST_MSSQL_HOST')) {
    echo "Túnel SQL Server (pdo_sqlsrv): contra un servidor real\n";
    [$proc, $url] = start_server(['PYRO_TUNNEL_ALLOWED_DB_PORTS' => ms_fields()['port']]);
    try {
        $r = new Reader(post($url, ms_fields()));
        $errno = header_errno($r);
        check($errno === 0, 'conecta');
        if ($errno !== 0) {
            // Show the server's reason so a CI failure can be diagnosed.
            echo '       error ' . $errno . ': ' . $r->block() . "\n";
        }
        $r->block();
        $r->block();
        check(str_starts_with((string) $r->block(), 'Microsoft SQL Server '), 'informa la versión de SQL Server');

        $queries = [
            "SELECT CAST(42 AS int) AS i, CAST(0.5 AS decimal(5,2)) AS d, CAST(1 AS bit) AS b, "
                . "N'Ελληνικά ñ' AS t, 0xCAFE AS bin, CAST('2026-12-11 10:20:30' AS datetime2(0)) AS ts, "
                . "CAST(1.5 AS float) AS f, CAST(NULL AS int) AS n",
            'SELECT * FROM no_existe_pyro',
            "DECLARE @x int = 1; SELECT @x + 1 AS dos",
        ];
        $all = read_all(post($url, ms_fields(['actn' => 'Q', 'q' => $queries, 'continueOnError' => '1'])));
        check($all[0] === 0, 'acepta el lote');
        check(
            $all[1][0] === 0 && $all[1][2] === [['42', '0.50', '1', 'Ελληνικά ñ', 'CAFE', '2026-12-11 10:20:30', '1.5', null]],
            'enteros, decimales con cero inicial, bit, Unicode, binario, fecha y float'
        );
        check($all[2][0] === 1 && str_contains($all[2][3], 'Msg 208') && str_contains($all[2][3], 'no_existe_pyro'), 'el error nombra la tabla y su número');
        check($all[3][0] === 0 && $all[3][2] === [['2']], 'sigue después del error y salta los conjuntos sin columnas');

        $setup = ["IF OBJECT_ID('pyro_tunnel_php') IS NOT NULL DROP TABLE pyro_tunnel_php", 'CREATE TABLE pyro_tunnel_php (id int)'];
        post($url, ms_fields(['actn' => 'Q', 'q' => $setup]));
        $ro = read_all(post($url, ms_fields(['actn' => 'Q', 'q' => ['INSERT INTO pyro_tunnel_php VALUES (1)', 'INSERT INTO pyro_tunnel_php VALUES (9); COMMIT'], 'readOnly' => '1', 'continueOnError' => '1'])));
        check($ro[2][0] === 1 && str_contains($ro[2][3], 'Read-only'), 'solo lectura rechaza COMMIT');
        post($url, ms_fields(['actn' => 'Q', 'q' => ['BEGIN TRANSACTION', 'INSERT INTO pyro_tunnel_php VALUES (2)', 'ROLLBACK']]));
        post($url, ms_fields(['actn' => 'Q', 'q' => ['BEGIN TRANSACTION', 'INSERT INTO pyro_tunnel_php VALUES (4)']]));
        post($url, ms_fields(['actn' => 'Q', 'q' => ['BEGIN TRANSACTION', 'INSERT INTO pyro_tunnel_php VALUES (5)', 'COMMIT']]));
        $ins = read_all(post($url, ms_fields(['actn' => 'Q', 'q' => ['INSERT INTO pyro_tunnel_php VALUES (3), (6)']])));
        check($ins[1][1] === 2, 'informa las filas afectadas');
        $all = read_all(post($url, ms_fields(['actn' => 'Q', 'q' => ['SELECT STRING_AGG(id, \',\') WITHIN GROUP (ORDER BY id) FROM pyro_tunnel_php']])));
        check($all[1][2] === [['3,5,6']], 'solo lectura, ROLLBACK y transacciones abiertas no dejan filas; COMMIT y autocommit sí');
        post($url, ms_fields(['actn' => 'Q', 'q' => ['DROP TABLE pyro_tunnel_php']]));
    } finally {
        stop_server($proc);
    }
}

echo "\n$total pruebas, $failures fallos\n";
exit($failures === 0 ? 0 : 1);
