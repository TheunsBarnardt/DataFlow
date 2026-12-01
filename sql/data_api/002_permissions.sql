-- Otto1890 Data Api — 002 ai_executor (Otto1890_DataApi only)
-- No users/grants/DDL on Otto1890_DataMart or DM_Wealth.
-- Procs use EXECUTE AS OWNER + TRUSTWORTHY so cross-db reads run as the DataApi owner
-- (owner login must already be able to read DataMart + DM_Wealth — typical for DBA).
USE [master];
GO

-- Create login only if missing. Do NOT reset password on re-run.
-- Before first apply, replace CHANGE_ME_* with a vaulted secret.
IF NOT EXISTS (SELECT 1 FROM sys.server_principals WHERE name = N'ai_executor')
BEGIN
    CREATE LOGIN [ai_executor] WITH PASSWORD = N'CHANGE_ME_ai_executor_2026!', CHECK_POLICY = ON;
END
ELSE
BEGIN
    PRINT N'Login ai_executor already exists — password left unchanged.';
END
GO

USE [Otto1890_DataApi];
GO

IF NOT EXISTS (SELECT 1 FROM sys.database_principals WHERE name = N'ai_executor')
BEGIN
    CREATE USER [ai_executor] FOR LOGIN [ai_executor];
END
GO

IF NOT EXISTS (SELECT 1 FROM sys.database_principals WHERE name = N'ai_executor_role' AND type = 'R')
BEGIN
    CREATE ROLE [ai_executor_role];
END
GO

ALTER ROLE [ai_executor_role] ADD MEMBER [ai_executor];
GO

-- EXECUTE-only surface: no direct table/view SELECT (branch filters live in procs)
GRANT EXECUTE ON SCHEMA::[ai] TO [ai_executor_role];
DENY SELECT ON SCHEMA::[ai] TO [ai_executor_role];
DENY SELECT ON SCHEMA::[security] TO [ai_executor_role];
DENY SELECT ON SCHEMA::[dbo] TO [ai_executor_role];
GO

-- Required for EXECUTE AS OWNER modules that read Otto1890_DataMart / DM_Wealth
ALTER DATABASE [Otto1890_DataApi] SET TRUSTWORTHY ON;
GO

PRINT N'ai_executor: EXECUTE ON SCHEMA::ai in Otto1890_DataApi only; TRUSTWORTHY ON for cross-db OWNER context';
GO
