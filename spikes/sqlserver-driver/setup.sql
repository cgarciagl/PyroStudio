-- Base de prueba de la fase 0 (docs/SQLSERVER_PLAN.md). Se corre como sa.
IF DB_ID('pyro') IS NOT NULL BEGIN ALTER DATABASE pyro SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE pyro; END
GO
CREATE DATABASE pyro COLLATE SQL_Latin1_General_CP1_CI_AS;
GO
IF SUSER_ID('pyro') IS NULL CREATE LOGIN pyro WITH PASSWORD = 'PyroPass1!', CHECK_POLICY = OFF, DEFAULT_DATABASE = pyro;
GO
-- Solo para que la prueba lea su propio cifrado en sys.dm_exec_connections
USE master;
GRANT VIEW SERVER STATE TO pyro;
GO
USE pyro;
CREATE USER pyro FOR LOGIN pyro;
ALTER ROLE db_owner ADD MEMBER pyro;
GO
-- Columnas varchar con collations de varias páginas de código (bases heredadas)
CREATE TABLE dbo.legado (
  id int IDENTITY PRIMARY KEY,
  latin varchar(50) COLLATE SQL_Latin1_General_CP1_CI_AS,
  cirilico varchar(50) COLLATE Cyrillic_General_CI_AS,
  chino varchar(50) COLLATE Chinese_PRC_CI_AS,
  japones varchar(50) COLLATE Japanese_CI_AS,
  griego char(10) COLLATE Greek_CI_AS,
  texto_viejo text COLLATE SQL_Latin1_General_CP1_CI_AS,
  ntexto_viejo ntext,
  imagen image
);
INSERT INTO dbo.legado (latin, cirilico, chino, japones, griego, texto_viejo, ntexto_viejo, imagen)
VALUES (N'Peña € ¿Qué?', N'Привет', N'中文测试', N'日本語テスト', N'Ελλάδα', N'Año ñandú', N'Ünïcødé 😀', 0xCAFEBABE);
GO
CREATE PROCEDURE dbo.suma @a int, @b int, @r int OUTPUT AS
BEGIN
  SET NOCOUNT ON;
  PRINT 'sumando';
  SET @r = @a + @b;
  SELECT @a AS a, @b AS b;
  RETURN 7;
END
GO
CREATE TABLE dbo.grande (id int PRIMARY KEY, nombre nvarchar(50), valor decimal(12,2));
WITH n AS (SELECT TOP (200000) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS i FROM sys.all_objects a CROSS JOIN sys.all_objects b)
INSERT INTO dbo.grande SELECT i, CONCAT(N'fila ', i), i * 1.5 FROM n;
GO
