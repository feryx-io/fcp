from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.storage_levels import StorageLevels
from typing import cast



def _get_kwargs(
    *,
    body: StorageLevels,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "put",
        "url": "/api/v1/system/storage/levels",
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | StorageLevels:
    if response.status_code == 200:
        response_200 = StorageLevels.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | StorageLevels]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: StorageLevels,

) -> Response[ErrorResponse | StorageLevels]:
    """ 
    Args:
        body (StorageLevels): When a disk is a warning and when critical
            (`docs/STORAGE_MONITORING.md`
            §2): either its used share or its free bytes past the line.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | StorageLevels]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    body: StorageLevels,

) -> ErrorResponse | StorageLevels | None:
    """ 
    Args:
        body (StorageLevels): When a disk is a warning and when critical
            (`docs/STORAGE_MONITORING.md`
            §2): either its used share or its free bytes past the line.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | StorageLevels
     """


    return sync_detailed(
        client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: StorageLevels,

) -> Response[ErrorResponse | StorageLevels]:
    """ 
    Args:
        body (StorageLevels): When a disk is a warning and when critical
            (`docs/STORAGE_MONITORING.md`
            §2): either its used share or its free bytes past the line.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | StorageLevels]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    body: StorageLevels,

) -> ErrorResponse | StorageLevels | None:
    """ 
    Args:
        body (StorageLevels): When a disk is a warning and when critical
            (`docs/STORAGE_MONITORING.md`
            §2): either its used share or its free bytes past the line.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | StorageLevels
     """


    return (await asyncio_detailed(
        client=client,
body=body,

    )).parsed
