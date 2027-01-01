from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.page_phone_model_view import PagePhoneModelView
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    *,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,
    vendor: str | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["limit"] = limit

    params["cursor"] = cursor

    params["vendor"] = vendor


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/api/v1/phone-models",
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | PagePhoneModelView:
    if response.status_code == 200:
        response_200 = PagePhoneModelView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | PagePhoneModelView]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,
    vendor: str | Unset = UNSET,

) -> Response[ErrorResponse | PagePhoneModelView]:
    """ GET /api/v1/phone-models — the catalog the tenant sees (§3.2): the
    platform's models with its overrides laid on, then its own. Hidden and
    discontinued models are listed, marked.

    Args:
        limit (int | Unset):
        cursor (str | Unset):
        vendor (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PagePhoneModelView]
     """


    kwargs = _get_kwargs(
        limit=limit,
cursor=cursor,
vendor=vendor,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,
    vendor: str | Unset = UNSET,

) -> ErrorResponse | PagePhoneModelView | None:
    """ GET /api/v1/phone-models — the catalog the tenant sees (§3.2): the
    platform's models with its overrides laid on, then its own. Hidden and
    discontinued models are listed, marked.

    Args:
        limit (int | Unset):
        cursor (str | Unset):
        vendor (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PagePhoneModelView
     """


    return sync_detailed(
        client=client,
limit=limit,
cursor=cursor,
vendor=vendor,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,
    vendor: str | Unset = UNSET,

) -> Response[ErrorResponse | PagePhoneModelView]:
    """ GET /api/v1/phone-models — the catalog the tenant sees (§3.2): the
    platform's models with its overrides laid on, then its own. Hidden and
    discontinued models are listed, marked.

    Args:
        limit (int | Unset):
        cursor (str | Unset):
        vendor (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PagePhoneModelView]
     """


    kwargs = _get_kwargs(
        limit=limit,
cursor=cursor,
vendor=vendor,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    limit: int | Unset = UNSET,
    cursor: str | Unset = UNSET,
    vendor: str | Unset = UNSET,

) -> ErrorResponse | PagePhoneModelView | None:
    """ GET /api/v1/phone-models — the catalog the tenant sees (§3.2): the
    platform's models with its overrides laid on, then its own. Hidden and
    discontinued models are listed, marked.

    Args:
        limit (int | Unset):
        cursor (str | Unset):
        vendor (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PagePhoneModelView
     """


    return (await asyncio_detailed(
        client=client,
limit=limit,
cursor=cursor,
vendor=vendor,

    )).parsed
