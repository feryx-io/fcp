from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.page_siprec_session_response import PageSiprecSessionResponse
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    *,
    call_id: str | Unset = UNSET,
    server_uri: str | Unset = UNSET,
    outcome: str | Unset = UNSET,
    tenant_id: str | Unset = UNSET,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["call_id"] = call_id

    params["server_uri"] = server_uri

    params["outcome"] = outcome

    params["tenant_id"] = tenant_id

    params["limit"] = limit

    params["cursor"] = cursor


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/api/v1/siprec/sessions",
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | PageSiprecSessionResponse:
    if response.status_code == 200:
        response_200 = PageSiprecSessionResponse.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | PageSiprecSessionResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    call_id: str | Unset = UNSET,
    server_uri: str | Unset = UNSET,
    outcome: str | Unset = UNSET,
    tenant_id: str | Unset = UNSET,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,

) -> Response[ErrorResponse | PageSiprecSessionResponse]:
    """ GET /api/v1/siprec/sessions — the tenant's calls' SIPREC sessions, and
    each server that refused one, newest first.

    Args:
        call_id (str | Unset):
        server_uri (str | Unset):
        outcome (str | Unset):
        tenant_id (str | Unset):
        limit (int | Unset):
        cursor (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PageSiprecSessionResponse]
     """


    kwargs = _get_kwargs(
        call_id=call_id,
server_uri=server_uri,
outcome=outcome,
tenant_id=tenant_id,
limit=limit,
cursor=cursor,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    call_id: str | Unset = UNSET,
    server_uri: str | Unset = UNSET,
    outcome: str | Unset = UNSET,
    tenant_id: str | Unset = UNSET,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,

) -> ErrorResponse | PageSiprecSessionResponse | None:
    """ GET /api/v1/siprec/sessions — the tenant's calls' SIPREC sessions, and
    each server that refused one, newest first.

    Args:
        call_id (str | Unset):
        server_uri (str | Unset):
        outcome (str | Unset):
        tenant_id (str | Unset):
        limit (int | Unset):
        cursor (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PageSiprecSessionResponse
     """


    return sync_detailed(
        client=client,
call_id=call_id,
server_uri=server_uri,
outcome=outcome,
tenant_id=tenant_id,
limit=limit,
cursor=cursor,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    call_id: str | Unset = UNSET,
    server_uri: str | Unset = UNSET,
    outcome: str | Unset = UNSET,
    tenant_id: str | Unset = UNSET,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,

) -> Response[ErrorResponse | PageSiprecSessionResponse]:
    """ GET /api/v1/siprec/sessions — the tenant's calls' SIPREC sessions, and
    each server that refused one, newest first.

    Args:
        call_id (str | Unset):
        server_uri (str | Unset):
        outcome (str | Unset):
        tenant_id (str | Unset):
        limit (int | Unset):
        cursor (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PageSiprecSessionResponse]
     """


    kwargs = _get_kwargs(
        call_id=call_id,
server_uri=server_uri,
outcome=outcome,
tenant_id=tenant_id,
limit=limit,
cursor=cursor,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    call_id: str | Unset = UNSET,
    server_uri: str | Unset = UNSET,
    outcome: str | Unset = UNSET,
    tenant_id: str | Unset = UNSET,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,

) -> ErrorResponse | PageSiprecSessionResponse | None:
    """ GET /api/v1/siprec/sessions — the tenant's calls' SIPREC sessions, and
    each server that refused one, newest first.

    Args:
        call_id (str | Unset):
        server_uri (str | Unset):
        outcome (str | Unset):
        tenant_id (str | Unset):
        limit (int | Unset):
        cursor (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PageSiprecSessionResponse
     """


    return (await asyncio_detailed(
        client=client,
call_id=call_id,
server_uri=server_uri,
outcome=outcome,
tenant_id=tenant_id,
limit=limit,
cursor=cursor,

    )).parsed
