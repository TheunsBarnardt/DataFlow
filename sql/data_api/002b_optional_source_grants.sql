-- OPTIONAL — only if TRUSTWORTHY cannot be enabled on Otto1890_DataApi.
-- Creates ai_executor users + SELECT on source objects (no DDL). Prefer 002 + TRUSTWORTHY.
USE [Otto1890_DataMart];
GO
IF NOT EXISTS (SELECT 1 FROM sys.database_principals WHERE name = N'ai_executor')
    CREATE USER [ai_executor] FOR LOGIN [ai_executor];
GO
GRANT SELECT ON OBJECT::[dbo].[DimClient] TO [ai_executor];
GRANT SELECT ON OBJECT::[dbo].[DimSecurity] TO [ai_executor];
GRANT SELECT ON OBJECT::[dbo].[DimSecurityType] TO [ai_executor];
GRANT SELECT ON OBJECT::[dbo].[DimCurrency] TO [ai_executor];
GRANT SELECT ON OBJECT::[dbo].[FactHoldings] TO [ai_executor];
GO

USE [DM_Wealth];
GO
IF NOT EXISTS (SELECT 1 FROM sys.database_principals WHERE name = N'ai_executor')
    CREATE USER [ai_executor] FOR LOGIN [ai_executor];
GO
GRANT SELECT ON OBJECT::[dbo].[EmployeeLookup] TO [ai_executor];
GO

PRINT N'Optional source SELECT grants applied. Switch procs to EXECUTE AS CALLER if using this path.';
GO
