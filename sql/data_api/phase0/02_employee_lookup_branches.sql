-- Phase 0: EmployeeLookup → branch mapping for AFRICA\* principals (READ ONLY)
-- Lives on DM_Wealth; holdings star schema is on Otto1890_DataMart.
USE [DM_Wealth];
GO

SELECT c.COLUMN_NAME, c.DATA_TYPE, c.CHARACTER_MAXIMUM_LENGTH
FROM INFORMATION_SCHEMA.COLUMNS c
WHERE c.TABLE_SCHEMA = N'dbo' AND c.TABLE_NAME = N'EmployeeLookup'
ORDER BY c.ORDINAL_POSITION;
GO

-- Distinct branches
SELECT DISTINCT [BR]
FROM dbo.EmployeeLookup WITH (NOLOCK)
WHERE [BR] IS NOT NULL AND LTRIM(RTRIM([BR])) <> N''
ORDER BY [BR];
GO

-- Sample: email → BR (adjust column names after inventory)
SELECT TOP (50)
    [E-mail address for e-mailer] AS EmailerEmail,
    [Partner],
    [BR],
    [IFA],
    [Team],
    [Distribution],
    [Clean Name]
FROM dbo.EmployeeLookup WITH (NOLOCK);
GO

-- SFAS_Archive ReportingGroups shape (cross-db)
IF DB_ID(N'SFAS_Archive') IS NOT NULL
BEGIN
    SELECT TOP (20) *
    FROM [SFAS_Archive].dbo.ReportingGroups WITH (NOLOCK);
END
ELSE
BEGIN
    SELECT N'SFAS_Archive not visible on this login' AS Note;
END
GO
