-- Otto1890 Data Api — 000 create isolated database
-- All ai/security objects live here. Source star schema stays on Otto1890_DataMart;
-- EmployeeLookup stays on DM_Wealth. This script does not alter those databases.
USE [master];
GO

IF DB_ID(N'Otto1890_DataApi') IS NULL
BEGIN
    BEGIN TRY
        CREATE DATABASE [Otto1890_DataApi];
    END TRY
    BEGIN CATCH
        DECLARE @err NVARCHAR(4000) = ERROR_MESSAGE();
        RAISERROR(N'CREATE DATABASE Otto1890_DataApi failed: %s (need CREATE DATABASE / sysadmin)', 16, 1, @err);
        RETURN;
    END CATCH
END
GO

IF DB_ID(N'Otto1890_DataApi') IS NULL
BEGIN
    RAISERROR(N'Otto1890_DataApi does not exist — ask DBA to run 000_create_database.sql', 16, 1);
END
ELSE
BEGIN
    PRINT N'Otto1890_DataApi is ready';
    ALTER DATABASE [Otto1890_DataApi] SET RECOVERY SIMPLE;
END
GO
